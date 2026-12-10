//! Real hook payload shapes, one file per sender, each carrying the prompt "ping 1".

use cc_prompt_log::hook::{Agent, detect, parse};
use std::path::Path;

#[test]
fn every_fixture_parses() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut seen = 0;
    for item in std::fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        // App thread markup is unwrapped in Task 3 of the issue #93 plan.
        if name.contains("-app-") {
            continue;
        }
        let expected = Agent::from_name(name.split('-').next().unwrap()).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let agent = detect(Agent::Claude, &value);
        assert_eq!(agent, expected, "{name}");
        let event = parse(agent, &value).unwrap_or_else(|| panic!("{name} did not parse"));
        assert_eq!(event.prompt, "ping 1", "{name}");
        seen += 1;
    }
    assert!(seen >= 6, "only {seen} fixtures ran");
}
