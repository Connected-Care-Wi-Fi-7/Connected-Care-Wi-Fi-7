//! Pipeline bridge: moves `cc-core` output from pipeline threads into Bevy.
//!
//! The walking demo or a configured `cc-pipeline` session sends
//! [`PipelineOutput`] values through two lanes:
//!
//! - **State** (occupancy and tracks) uses a bounded channel. Only the newest
//!   value matters, so when it is full the update is dropped and counted.
//! - **Alerts** use their own unbounded channel, so an alert is never dropped,
//!   however busy the state lane is. Alerts are rare, so it stays small.
//!
//! Once per Bevy frame, [`drain_pipeline`] takes everything waiting without
//! blocking and exposes it as resources (latest state) and messages (every
//! alert). Other plugins read only those, so they never deal with threads or
//! channels.
//!
//! Timestamps count nanoseconds from the session's first capture. The producer
//! calls [`PipelineSender::start_session`] with the wall-clock instant of that
//! capture, so the viewer can measure end-to-end latency: how long after an
//! event happened it reached the viewer.
//!
//! `start_session` is for the walking demo. Pipeline frames carry their own
//! `ingested_at` clock, shared with the corresponding alerts.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use cc_core::{Alert, OccupancyFrame, Track};
use cc_pipeline::{FrameDiagnostics, HeightSource, StageTimings};

/// How many state updates the channel holds before the producer starts dropping.
pub const CHANNEL_CAPACITY: usize = 256;

/// Upper bound on items handled per lane per Bevy frame, so a flood cannot
/// stall rendering. Anything left over waits for the next frame.
const MAX_OUTPUTS_PER_FRAME: usize = 1024;

/// One item of pipeline output, as delivered to the viewer.
#[derive(Debug, Clone)]
pub enum PipelineOutput {
    /// A complete pipeline frame. Queue occupancy and tracks together so a
    /// full queue cannot update one without the other.
    Frame {
        /// Occupancy for this capture.
        occupancy: OccupancyFrame,
        /// Tracks at this same instant.
        tracks: Vec<Track>,
        /// Pipeline clock origin for this frame.
        ingested_at: Instant,
        /// DSP features and scripted positions for this capture.
        diagnostics: Box<FrameDiagnostics>,
        /// Time this capture spent in each pipeline stage.
        timings: StageTimings,
    },
    /// A new occupancy estimate.
    Occupancy(OccupancyFrame),
    /// The current set of tracks, replacing the previous set.
    Tracks(Vec<Track>),
    /// A new alert. Never dropped by the bridge.
    Alert(Alert),
}

/// Why a send to the viewer did not deliver its output.
#[derive(Debug, Clone)]
pub enum SendError {
    /// The state channel was full. The update was not delivered and is handed
    /// back, so the producer can retry or discard it. Never returned for alerts.
    Full(Box<PipelineOutput>),
    /// The viewer has closed; the producer should stop.
    Disconnected,
}

/// Producer end of the bridge. Cheap to clone and safe to use from any thread.
#[derive(Debug, Clone)]
pub struct PipelineSender {
    state: SyncSender<PipelineOutput>,
    alerts: Sender<(Alert, Option<Instant>)>,
    replay: Arc<Mutex<ReplayStatus>>,
    dropped: Arc<AtomicU64>,
    session_start: Arc<OnceLock<Instant>>,
}

impl PipelineSender {
    /// Records when session time zero (the first capture) happened on this
    /// machine's clock. Only the first call has an effect. Until it is called,
    /// the viewer reports latency as unknown.
    ///
    /// Only for producers without a latency clock of their own, such as the
    /// fake source. Configured pipeline frames use their ingestion instants.
    pub fn start_session(&self, first_capture: Instant) {
        // A second session start is ignored: the first defines time zero.
        let _ = self.session_start.set(first_capture);
    }

    /// Marks a configured pipeline session, so the interface can tell it
    /// apart from the walking demo.
    pub(crate) fn begin_replay(&self) {
        self.set_replay(ReplayStatus::Playing);
    }

    /// A completed replay can keep its last frame on screen. An unexpected
    /// disconnect must clear it and trigger a technical alarm.
    pub(crate) fn finish(&self) {
        self.set_replay(ReplayStatus::Finished);
    }

    /// A failed replay clears its positions and shows the reason.
    pub(crate) fn fail(&self, reason: String) {
        self.set_replay(ReplayStatus::Failed(reason));
    }

    fn set_replay(&self, status: ReplayStatus) {
        if let Ok(mut replay) = self.replay.lock() {
            *replay = status;
        }
    }

    /// Send an alert with the clock of its originating frame if available.
    pub(crate) fn send_alert(
        &self,
        alert: Alert,
        ingested_at: Option<Instant>,
    ) -> Result<(), SendError> {
        self.alerts
            .send((alert, ingested_at))
            .map_err(|_| SendError::Disconnected)
    }

    /// Waits for room in the state lane instead of dropping, so scripted
    /// replay shows every capture in order. Gives up once `cancelled` is set.
    ///
    /// # Errors
    ///
    /// Returns [`SendError::Disconnected`] when the viewer has gone away or
    /// the wait was cancelled.
    pub(crate) fn send_in_order(
        &self,
        mut output: PipelineOutput,
        cancelled: &AtomicBool,
    ) -> Result<(), SendError> {
        loop {
            match self.state.try_send(output) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(back)) if !cancelled.load(Ordering::Acquire) => {
                    output = back;
                    thread::sleep(Duration::from_millis(2));
                }
                Err(_) => return Err(SendError::Disconnected),
            }
        }
    }

    /// Sends without blocking. Alerts always go through; a state update is
    /// counted as dropped and handed back if the state channel is full.
    ///
    /// # Errors
    ///
    /// Returns [`SendError::Full`] with the undelivered update, or
    /// [`SendError::Disconnected`] when the viewer has gone away.
    pub fn send(&self, output: PipelineOutput) -> Result<(), SendError> {
        if let PipelineOutput::Alert(alert) = output {
            return self.send_alert(alert, None);
        }
        match self.state.try_send(output) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(output)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                Err(SendError::Full(Box::new(output)))
            }
            Err(TrySendError::Disconnected(_)) => Err(SendError::Disconnected),
        }
    }
}

/// Consumer end of the bridge, held by the Bevy app as a resource.
#[derive(Resource)]
pub struct PipelineReceiver {
    // `Receiver` is not `Sync`; the mutexes make it usable as a resource.
    state: Mutex<Receiver<PipelineOutput>>,
    alerts: Mutex<Receiver<(Alert, Option<Instant>)>>,
    replay: Arc<Mutex<ReplayStatus>>,
    dropped: Arc<AtomicU64>,
    session_start: Arc<OnceLock<Instant>>,
    playback: Mutex<Option<PlaybackSchedule>>,
}

impl PipelineReceiver {
    /// Show at most one frame per render update, no faster than one per
    /// `period`. Only for scripted replay; a live source shows the newest frame.
    pub(crate) fn with_playback(self, period: Duration) -> Self {
        Self {
            playback: Mutex::new(Some(PlaybackSchedule {
                period,
                next_due: None,
            })),
            ..self
        }
    }
}

/// Scripted replay cadence on the viewer side.
#[derive(Debug)]
struct PlaybackSchedule {
    period: Duration,
    next_due: Option<Instant>,
}

impl PlaybackSchedule {
    fn is_due(&self, now: Instant) -> bool {
        self.next_due.is_none_or(|due| now >= due)
    }

    fn presented(&mut self, now: Instant) {
        // Keep the cadence for ordinary render jitter. A longer stall resets
        // the deadline so the viewer never races through queued captures.
        let base = self
            .next_due
            .filter(|&due| now.saturating_duration_since(due) < self.period)
            .unwrap_or(now);
        self.next_due = Some(base + self.period);
    }
}

/// Creates a connected sender and receiver. The state lane has
/// [`CHANNEL_CAPACITY`] slots; the alert lane is unbounded.
pub fn channel() -> (PipelineSender, PipelineReceiver) {
    with_capacity(CHANNEL_CAPACITY)
}

/// Fewer slots for sources that produce larger occupancy grids.
pub(crate) fn with_capacity(capacity: usize) -> (PipelineSender, PipelineReceiver) {
    let (state_tx, state_rx) = mpsc::sync_channel(capacity);
    let (alert_tx, alert_rx) = mpsc::channel();
    let dropped = Arc::new(AtomicU64::new(0));
    let replay = Arc::new(Mutex::new(ReplayStatus::Inactive));
    let session_start = Arc::new(OnceLock::new());
    (
        PipelineSender {
            state: state_tx,
            alerts: alert_tx,
            replay: Arc::clone(&replay),
            dropped: Arc::clone(&dropped),
            session_start: Arc::clone(&session_start),
        },
        PipelineReceiver {
            state: Mutex::new(state_rx),
            alerts: Mutex::new(alert_rx),
            replay,
            dropped,
            session_start,
            playback: Mutex::new(None),
        },
    )
}

/// The most recent occupancy estimate, if any has arrived.
#[derive(Resource, Debug, Default)]
pub struct LatestOccupancy(pub Option<OccupancyFrame>);

/// The most recent set of tracks.
#[derive(Resource, Debug, Default)]
pub struct LatestTracks(pub Vec<Track>);

/// What the latest pipeline frame shows beyond occupancy and tracks.
#[derive(Resource, Debug, Default)]
pub struct LatestDiagnostics {
    /// DSP features, scripted positions and height source.
    pub frame: FrameDiagnostics,
    /// Floor distance in metres from the estimated track to the nearest
    /// scripted occupant. Simulator only.
    pub position_error_m: Option<f64>,
}

impl LatestDiagnostics {
    /// Whether the tracks are estimated by the real stages rather than
    /// scripted. Only then is there a scripted position to compare.
    pub fn estimated(&self) -> bool {
        self.frame.height_source == HeightSource::Scripted
    }

    fn update(&mut self, frame: FrameDiagnostics, tracks: &[Track]) {
        self.position_error_m = match tracks {
            [track] if frame.height_source == HeightSource::Scripted => frame
                .ground_truth
                .iter()
                .map(|truth| {
                    (track.position.x - truth.position.x).hypot(track.position.y - truth.position.y)
                })
                .min_by(f64::total_cmp),
            _ => None,
        };
        self.frame = frame;
    }
}

/// Per-stage time of the latest pipeline frame and the mean over recent ones.
#[derive(Resource, Debug, Default)]
pub struct StageLatency {
    recent: VecDeque<StageTimings>,
}

impl StageLatency {
    /// How many recent frames the means cover.
    pub const WINDOW: usize = 120;

    pub(crate) fn record(&mut self, timings: StageTimings) {
        if self.recent.len() == Self::WINDOW {
            self.recent.pop_front();
        }
        self.recent.push_back(timings);
    }

    /// One row per stage and end to end: name, latest time and mean time.
    /// Times are `None` before the first pipeline frame.
    pub fn rows(&self) -> [(&'static str, Option<Duration>, Option<Duration>); 5] {
        type Field = fn(&StageTimings) -> Duration;
        let pick: [(&'static str, Field); 5] = [
            ("dsp", |t| t.dsp),
            ("mapping", |t| t.mapping),
            ("classifier", |t| t.classifier),
            ("alerts", |t| t.alerts),
            ("end-to-end", |t| t.end_to_end),
        ];
        pick.map(|(name, field)| {
            let latest = self.recent.back().map(field);
            let count = u32::try_from(self.recent.len()).unwrap_or(u32::MAX);
            let mean = (count > 0).then(|| self.recent.iter().map(field).sum::<Duration>() / count);
            (name, latest, mean)
        })
    }
}

/// Sent once for every alert that arrives from the pipeline.
#[derive(Message, Debug, Clone)]
pub struct AlertReceived {
    /// The alert as raised by the pipeline.
    pub alert: Alert,
    /// Time from the alert's timestamp to its arrival in the viewer, or `None`
    /// if the producer has not called [`PipelineSender::start_session`].
    pub latency: Option<Duration>,
}

/// What the connected producer is called in the interface.
#[derive(Resource, Debug, Clone)]
pub struct FeedName(pub &'static str);

impl Default for FeedName {
    fn default() -> Self {
        Self("Pipeline")
    }
}

/// The lifecycle of a configured pipeline session. The walking demo stays
/// [`ReplayStatus::Inactive`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum ReplayStatus {
    /// The viewer is using its default demo feed.
    #[default]
    Inactive,
    /// The configured pipeline is running.
    Playing,
    /// The source ended and the last frame is available.
    Finished,
    /// The pipeline stopped with an error.
    Failed(String),
}

/// Counters describing the health of the bridge.
#[derive(Resource, Debug, Default, Clone, PartialEq, Eq)]
pub struct BridgeStats {
    /// Outputs (state updates and alerts) received since start-up.
    pub received: u64,
    /// Occupancy frames received since start-up.
    pub frames: u64,
    /// State updates dropped because the channel was full. Alerts are never dropped.
    pub dropped: u64,
    /// Whether a producer is still attached.
    pub connected: bool,
    /// State of a configured pipeline session.
    pub replay: ReplayStatus,
    /// End-to-end latency of the most recent state update, or `None` if unknown.
    pub state_latency: Option<Duration>,
}

impl BridgeStats {
    /// A current frame or a clearly labelled final frame may be inspected.
    pub fn positions_available(&self) -> bool {
        self.connected || self.replay == ReplayStatus::Finished
    }
}

/// Time from `timestamp_ns` (session time) to `now`, given when the session
/// started. Zero if the event appears to be in the future, which only happens
/// if the producer's clock and this one disagree.
fn latency_since(
    session_start: Option<&Instant>,
    timestamp_ns: u64,
    now: Instant,
) -> Option<Duration> {
    let event = session_start?.checked_add(Duration::from_nanos(timestamp_ns))?;
    Some(now.saturating_duration_since(event))
}

/// Registers the bridge's resources, messages and drain system.
///
/// The app must also insert a [`PipelineReceiver`]; without one the bridge
/// stays idle and reports itself as disconnected.
pub struct BridgePlugin;

impl Plugin for BridgePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LatestOccupancy>()
            .init_resource::<LatestTracks>()
            .init_resource::<LatestDiagnostics>()
            .init_resource::<StageLatency>()
            .init_resource::<BridgeStats>()
            .init_resource::<FeedName>()
            .add_message::<AlertReceived>()
            .add_systems(PreUpdate, drain_pipeline);
    }
}

/// Moves all waiting pipeline output into Bevy resources and messages.
pub fn drain_pipeline(
    receiver: Option<Res<PipelineReceiver>>,
    mut stats: ResMut<BridgeStats>,
    mut occupancy: ResMut<LatestOccupancy>,
    mut tracks: ResMut<LatestTracks>,
    (mut diagnostics, mut latency): (ResMut<LatestDiagnostics>, ResMut<StageLatency>),
    mut alerts: MessageWriter<AlertReceived>,
) {
    let Some(receiver) = receiver else {
        stats.connected = false;
        stats.replay = ReplayStatus::Inactive;
        return;
    };
    stats.dropped = receiver.dropped.load(Ordering::Relaxed);
    let (Ok(state_rx), Ok(alert_rx)) = (receiver.state.lock(), receiver.alerts.lock()) else {
        // Only possible if a panic occurred while a lock was held.
        stats.connected = false;
        stats.replay = ReplayStatus::Failed("the bridge lock was poisoned".into());
        return;
    };
    let mut connected = true;
    let session_start = receiver.session_start.get();
    let now = Instant::now();
    let mut playback = receiver.playback.lock().ok();
    let mut schedule = playback.as_mut().and_then(|guard| (**guard).as_mut());
    let state_budget = match &schedule {
        Some(schedule) if !schedule.is_due(now) => 0,
        _ => MAX_OUTPUTS_PER_FRAME,
    };

    for _ in 0..state_budget {
        match state_rx.try_recv() {
            Ok(output) => {
                stats.received += 1;
                match output {
                    PipelineOutput::Frame {
                        occupancy: frame,
                        tracks: latest,
                        ingested_at,
                        diagnostics: frame_diagnostics,
                        timings,
                    } => {
                        stats.frames += 1;
                        stats.state_latency = Some(now.saturating_duration_since(ingested_at));
                        diagnostics.update(*frame_diagnostics, &latest);
                        latency.record(timings);
                        occupancy.0 = Some(frame);
                        tracks.0 = latest;
                        if let Some(schedule) = schedule.as_mut() {
                            schedule.presented(now);
                            break;
                        }
                    }
                    PipelineOutput::Occupancy(frame) => {
                        stats.frames += 1;
                        stats.state_latency = latency_since(session_start, frame.timestamp, now);
                        occupancy.0 = Some(frame);
                    }
                    PipelineOutput::Tracks(latest) => {
                        if let Some(newest) = latest.iter().map(|t| t.timestamp).max() {
                            stats.state_latency = latency_since(session_start, newest, now);
                        }
                        tracks.0 = latest;
                    }
                    // `send` routes alerts to their own lane; handle one here anyway.
                    PipelineOutput::Alert(alert) => {
                        let latency = latency_since(session_start, alert.timestamp, now);
                        alerts.write(AlertReceived { alert, latency });
                    }
                }
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                connected = false;
                break;
            }
        }
    }

    for _ in 0..MAX_OUTPUTS_PER_FRAME {
        match alert_rx.try_recv() {
            Ok((alert, ingested_at)) => {
                stats.received += 1;
                let latency = ingested_at
                    .map(|at| now.saturating_duration_since(at))
                    .or_else(|| latency_since(session_start, alert.timestamp, now));
                alerts.write(AlertReceived { alert, latency });
            }
            // Both lanes close together. Only the state lane decides, once
            // its queued frames have been shown.
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }

    stats.connected = connected;
    let replay = receiver
        .replay
        .lock()
        .map(|status| status.clone())
        .unwrap_or_else(|_| ReplayStatus::Failed("the replay state was poisoned".into()));
    stats.replay = match replay {
        // Queued frames are still playing. Show them before the outcome.
        ReplayStatus::Finished | ReplayStatus::Failed(_) if connected => ReplayStatus::Playing,
        other => other,
    };
    if matches!(stats.replay, ReplayStatus::Failed(_)) {
        if occupancy.0.is_some() {
            occupancy.0 = None;
        }
        if !tracks.0.is_empty() {
            tracks.0.clear();
        }
        if diagnostics.position_error_m.is_some() || !diagnostics.frame.ground_truth.is_empty() {
            *diagnostics = LatestDiagnostics::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::message::Messages;
    use cc_core::{AlertKind, Position};
    use cc_pipeline::{FrameDiagnostics, HeightSource, StageTimings};

    fn test_app() -> (App, PipelineSender) {
        let mut app = App::new();
        app.add_plugins(BridgePlugin);
        let (tx, rx) = channel();
        app.insert_resource(rx);
        (app, tx)
    }

    fn track(id: u64) -> Track {
        Track {
            id,
            position: Position {
                x: 1.0,
                y: 2.0,
                z: None,
            },
            timestamp: 5,
        }
    }

    fn alert(id: u64) -> Alert {
        Alert {
            id,
            timestamp: 9,
            kind: AlertKind::PossibleFall,
            track_id: Some(1),
            zone_id: None,
        }
    }

    #[test]
    fn pipeline_frames_keep_their_clock_and_end_normally() {
        let (mut app, tx) = test_app();
        let first = Instant::now() - Duration::from_millis(370);
        let frame = OccupancyFrame {
            timestamp: 9_700_000_000,
            centroids: vec![],
            grid: cc_core::OccupancyGrid {
                origin: [0.; 3],
                dimensions: [1; 3],
                extent: [1.; 3],
                voxel_size: [1.; 3],
                cells: vec![cc_core::OccupancyState::Empty],
            },
        };
        tx.send(PipelineOutput::Frame {
            occupancy: frame,
            tracks: vec![track(13)],
            ingested_at: first,
            diagnostics: Box::default(),
            timings: StageTimings::default(),
        })
        .unwrap();
        tx.send_alert(alert(5), Some(first)).unwrap();
        tx.finish();
        drop(tx);
        app.update();
        let stats = app.world().resource::<BridgeStats>();
        assert!(stats.replay == ReplayStatus::Finished && !stats.connected);
        assert!(stats.positions_available());
        assert_eq!(stats.frames, 1);
        assert!(stats.state_latency.unwrap() >= Duration::from_millis(370));
        assert_eq!(app.world().resource::<LatestTracks>().0[0].id, 13);
        let messages = app.world().resource::<Messages<AlertReceived>>();
        let mut cursor = messages.get_cursor();
        let incoming = cursor.read(messages).next().unwrap();
        assert_eq!(incoming.latency, stats.state_latency);
    }

    fn frame(timestamp: u64) -> PipelineOutput {
        PipelineOutput::Frame {
            occupancy: OccupancyFrame {
                timestamp,
                centroids: vec![],
                grid: cc_core::OccupancyGrid {
                    origin: [0.; 3],
                    dimensions: [1; 3],
                    extent: [1.; 3],
                    voxel_size: [1.; 3],
                    cells: vec![cc_core::OccupancyState::Empty],
                },
            },
            tracks: vec![track(timestamp)],
            ingested_at: Instant::now(),
            diagnostics: Box::default(),
            timings: StageTimings::default(),
        }
    }

    #[test]
    fn real_stage_frames_update_the_diagnostics_and_stage_latency() {
        let (mut app, tx) = test_app();
        let PipelineOutput::Frame {
            occupancy, tracks, ..
        } = frame(1)
        else {
            unreachable!()
        };
        let scripted = Track {
            position: Position {
                x: 1.3,
                y: 2.4,
                z: Some(0.9),
            },
            ..track(1)
        };
        for (dsp, alerts) in [(4, 1), (2, 3)] {
            tx.send(PipelineOutput::Frame {
                occupancy: occupancy.clone(),
                tracks: tracks.clone(),
                ingested_at: Instant::now(),
                diagnostics: Box::new(FrameDiagnostics {
                    ground_truth: vec![scripted.clone()],
                    motion_energy: Some(0.5),
                    height_source: HeightSource::Scripted,
                    ..FrameDiagnostics::default()
                }),
                timings: StageTimings {
                    dsp: Duration::from_millis(dsp),
                    alerts: Duration::from_millis(alerts),
                    ..StageTimings::default()
                },
            })
            .unwrap();
        }
        app.update();
        let latest = app.world().resource::<LatestDiagnostics>();
        assert_eq!(latest.frame.motion_energy, Some(0.5));
        // The track is at (1.0, 2.0); the scripted occupant at (1.3, 2.4).
        assert!((latest.position_error_m.unwrap() - 0.5).abs() < 1e-9);
        let latency = app.world().resource::<StageLatency>();
        let rows = latency.rows();
        assert_eq!(rows[0].0, "dsp");
        assert_eq!(rows[0].1, Some(Duration::from_millis(2)));
        assert_eq!(rows[0].2, Some(Duration::from_millis(3)));
        assert_eq!(rows[3].2, Some(Duration::from_millis(2)));
    }

    #[test]
    fn playback_preserves_cadence_and_recovers_after_a_stall() {
        let start = Instant::now();
        let period = Duration::from_millis(33);
        let mut schedule = PlaybackSchedule {
            period,
            next_due: None,
        };
        schedule.presented(start);
        assert!(!schedule.is_due(start + Duration::from_millis(32)));
        schedule.presented(start + Duration::from_millis(36));
        assert!(schedule.is_due(start + period * 2));

        let resumed = start + Duration::from_millis(300);
        assert!(schedule.is_due(resumed));
        schedule.presented(resumed);
        assert!(!schedule.is_due(resumed + Duration::from_millis(16)));
        assert!(schedule.is_due(resumed + period));
    }

    #[test]
    fn scripted_replay_shows_every_frame_in_order_and_a_live_feed_the_newest() {
        let mut app = App::new();
        app.add_plugins(BridgePlugin);
        let (tx, rx) = with_capacity(2);
        app.insert_resource(rx.with_playback(Duration::from_millis(1)));
        let cancelled = AtomicBool::new(false);
        let producer = thread::spawn(move || {
            for timestamp in 1..=4 {
                tx.send_in_order(frame(timestamp), &cancelled).unwrap();
            }
        });
        let mut shown = Vec::new();
        while shown.len() < 4 {
            app.update();
            let tracks = &app.world().resource::<LatestTracks>().0;
            if let Some(track) = tracks.first()
                && shown.last() != Some(&track.id)
            {
                shown.push(track.id);
            }
            thread::sleep(Duration::from_millis(2));
        }
        producer.join().unwrap();
        assert_eq!(shown, [1, 2, 3, 4]);
        assert_eq!(app.world().resource::<BridgeStats>().dropped, 0);

        let (mut live, tx) = test_app();
        for timestamp in 1..=3 {
            tx.send(frame(timestamp)).unwrap();
        }
        live.update();
        assert_eq!(live.world().resource::<LatestTracks>().0[0].id, 3);
    }

    #[test]
    fn cancelled_ordered_send_stops_waiting() {
        let (tx, _rx) = with_capacity(1);
        let cancelled = AtomicBool::new(false);
        tx.send_in_order(frame(1), &cancelled).unwrap();
        cancelled.store(true, Ordering::Release);
        assert!(matches!(
            tx.send_in_order(frame(2), &cancelled),
            Err(SendError::Disconnected)
        ));
    }

    #[test]
    fn failed_replay_clears_positions_and_keeps_the_reason() {
        let (mut app, tx) = test_app();
        tx.begin_replay();
        tx.send(PipelineOutput::Tracks(vec![track(4)])).unwrap();
        app.update();
        assert_eq!(
            app.world().resource::<BridgeStats>().replay,
            ReplayStatus::Playing
        );
        tx.fail("occupant 4 left the grid".into());
        drop(tx);
        app.update();
        let stats = app.world().resource::<BridgeStats>();
        assert!(!stats.positions_available());
        assert!(
            matches!(&stats.replay, ReplayStatus::Failed(reason) if reason.contains("occupant 4"))
        );
        assert!(app.world().resource::<LatestOccupancy>().0.is_none());
        assert!(app.world().resource::<LatestTracks>().0.is_empty());
    }

    #[test]
    fn outputs_become_resources_and_messages() {
        let (mut app, tx) = test_app();
        tx.send(PipelineOutput::Tracks(vec![track(1)])).unwrap();
        tx.send(PipelineOutput::Tracks(vec![track(2), track(3)]))
            .unwrap();
        tx.send(PipelineOutput::Alert(alert(7))).unwrap();
        app.update();

        let stats = app.world().resource::<BridgeStats>();
        assert_eq!(stats.received, 3);
        assert!(stats.connected);

        let ids: Vec<u64> = app
            .world()
            .resource::<LatestTracks>()
            .0
            .iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, vec![2, 3], "the newest track set replaces the old one");

        let messages = app.world().resource::<Messages<AlertReceived>>();
        let alerts: Vec<u64> = messages
            .iter_current_update_messages()
            .map(|m| m.alert.id)
            .collect();
        assert_eq!(alerts, vec![7]);
    }

    #[test]
    fn full_channel_counts_and_hands_back_the_update() {
        let (mut app, tx) = test_app();
        for _ in 0..CHANNEL_CAPACITY {
            tx.send(PipelineOutput::Tracks(Vec::new())).unwrap();
        }
        let Err(SendError::Full(returned)) = tx.send(PipelineOutput::Tracks(vec![track(9)])) else {
            panic!("a full channel should hand the update back");
        };
        let PipelineOutput::Tracks(returned) = *returned else {
            panic!("the same update should come back");
        };
        assert_eq!(returned[0].id, 9);
        app.update();

        let stats = app.world().resource::<BridgeStats>();
        assert_eq!(stats.received, CHANNEL_CAPACITY as u64);
        assert_eq!(stats.dropped, 1);
    }

    #[test]
    fn dropped_producer_is_reported_as_disconnected() {
        let (mut app, tx) = test_app();
        drop(tx);
        app.update();
        assert!(!app.world().resource::<BridgeStats>().connected);
    }

    #[test]
    fn alert_gets_through_when_state_channel_is_full() {
        let (mut app, tx) = test_app();
        for _ in 0..CHANNEL_CAPACITY {
            tx.send(PipelineOutput::Tracks(vec![track(1)])).unwrap();
        }
        assert!(
            matches!(
                tx.send(PipelineOutput::Tracks(Vec::new())),
                Err(SendError::Full(_))
            ),
            "state channel should be full"
        );
        tx.send(PipelineOutput::Alert(alert(42))).unwrap();
        app.update();

        let messages = app.world().resource::<Messages<AlertReceived>>();
        let received: Vec<_> = messages.iter_current_update_messages().collect();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].alert.id, 42);
        assert!(matches!(received[0].alert.kind, AlertKind::PossibleFall));
        assert_eq!(app.world().resource::<BridgeStats>().dropped, 1);
    }

    #[test]
    fn missing_receiver_leaves_bridge_idle() {
        let mut app = App::new();
        app.add_plugins(BridgePlugin);
        app.update();
        assert_eq!(
            *app.world().resource::<BridgeStats>(),
            BridgeStats::default()
        );
    }

    #[test]
    fn occupancy_frames_are_counted() {
        let (mut app, tx) = test_app();
        let space =
            cc_mapping::SpaceConfig::from_toml(include_str!("../../../config/space.example.toml"))
                .unwrap();
        let room = cc_mapping::VoxelGrid::new(&space).unwrap();
        for output in crate::fake_source::frame_outputs(&room, 0) {
            tx.send(output).unwrap();
        }
        app.update();
        let stats = app.world().resource::<BridgeStats>();
        assert_eq!(stats.frames, 1, "one occupancy frame among the outputs");
    }

    #[test]
    fn latency_is_unknown_until_the_session_starts() {
        let (mut app, tx) = test_app();
        tx.send(PipelineOutput::Alert(alert(1))).unwrap();
        app.update();
        let messages = app.world().resource::<Messages<AlertReceived>>();
        let received: Vec<_> = messages.iter_current_update_messages().collect();
        assert_eq!(received[0].latency, None);
    }

    #[test]
    fn latency_counts_from_the_event_time() {
        let start = Instant::now();
        let now = start + Duration::from_millis(300);
        let at_200ms = 200_000_000;
        assert_eq!(
            latency_since(Some(&start), at_200ms, now),
            Some(Duration::from_millis(100))
        );
        assert_eq!(latency_since(None, at_200ms, now), None);
        assert_eq!(
            latency_since(Some(&start), 400_000_000, now),
            Some(Duration::ZERO),
            "an event that seems to be in the future counts as zero"
        );
    }

    #[test]
    fn started_session_gives_alert_and_state_latency() {
        let (mut app, tx) = test_app();
        tx.start_session(Instant::now());
        tx.send(PipelineOutput::Tracks(vec![track(1)])).unwrap();
        tx.send(PipelineOutput::Alert(alert(1))).unwrap();
        app.update();
        assert!(
            app.world()
                .resource::<BridgeStats>()
                .state_latency
                .is_some()
        );
        let messages = app.world().resource::<Messages<AlertReceived>>();
        let received: Vec<_> = messages.iter_current_update_messages().collect();
        assert!(received[0].latency.is_some());
    }

    #[test]
    fn sending_after_viewer_closes_reports_disconnected() {
        let (tx, rx) = channel();
        drop(rx);
        assert!(matches!(
            tx.send(PipelineOutput::Tracks(Vec::new())),
            Err(SendError::Disconnected)
        ));
        assert!(matches!(
            tx.send(PipelineOutput::Alert(alert(1))),
            Err(SendError::Disconnected)
        ));
    }
}
