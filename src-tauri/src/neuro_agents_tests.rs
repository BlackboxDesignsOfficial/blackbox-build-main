use super::*;

fn signals(matched: f64, margin: Option<f64>, targets: usize) -> Signals {
    Signals {
        matched,
        margin,
        targets,
        prior: false,
        failed_before: false,
        broken: false,
        investigate: false,
        concerns: 0,
        agree: false,
    }
}

#[test]
fn words_and_meaning_fuse_and_agreement_counts() {
    let agree = Signals {
        agree: true,
        ..signals(0.5, Some(0.2), 2)
    };
    assert!(score_plan(&agree).0 > score_plan(&signals(0.5, Some(0.2), 2)).0);
    let hit = |name: &str, start: usize| LocateHit {
        path: "src/a.ts".into(),
        name: Some(name.into()),
        kind: "function",
        start,
        end: start + 5,
        score: 1.0,
        matched: vec![],
    };
    let meant = |name: &str, start: usize| Grounded {
        path: "src/a.ts".into(),
        name: Some(name.into()),
        kind: "function".into(),
        start,
        end: start + 5,
        similarity: 0.6,
        z: 4.0,
        strength: 0.8,
    };
    let fused = fuse_targets(
        &[hit("render", 1), hit("restoreTabs", 20)],
        &[meant("restoreTabs", 20), meant("reopenWindows", 40)],
    );
    assert_eq!(
        fused.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        vec!["restoreTabs", "render", "reopenWindows"]
    );
    assert!(Meaning::Off.line().unwrap().starts_with("Meaning: off"));
    assert!(Meaning::On(vec![meant("restoreTabs", 20)])
        .line()
        .unwrap()
        .contains("src/a.ts:20-25 restoreTabs (0.80)"));
}

#[test]
fn plan_confidence_follows_the_evidence() {
    let strong = Signals {
        prior: true,
        ..signals(1.0, Some(0.6), 2)
    };
    assert_eq!(score_plan(&strong), (0.95, "high"));
    assert_eq!(score_plan(&signals(0.5, Some(0.2), 3)).1, "medium");
    let weak = Signals {
        failed_before: true,
        concerns: 1,
        ..signals(0.3, Some(0.05), 6)
    };
    assert_eq!(score_plan(&weak).1, "low");
    let unsure = Signals {
        investigate: true,
        ..signals(1.0, Some(0.6), 2)
    };
    assert_eq!(score_plan(&unsure).1, "low");
    assert_eq!(
        confidence_line(0.84, "high", &["shop is named in the task".into()]),
        "Confidence: high 0.84 · start at the first target (shop is named in the task)"
    );
    assert_eq!(
        confidence_line(0.3, "low", &[]),
        "Confidence: low 0.30 · a hint only: locate the code first"
    );
}
