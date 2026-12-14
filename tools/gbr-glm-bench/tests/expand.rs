use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn expand_matches_independent_oracle_and_rejects_out_of_bounds_programme() {
    let dir = std::env::temp_dir().join(format!(
        "gbr-expand-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let task = dir.join("task.json");
    let candidate = dir.join("candidate.json");
    let gates: Vec<_> = (0..6)
        .map(|i| serde_json::json!({"kind":"constant", "rgb":[i%3,10,20+i%3]}))
        .collect();
    fs::write(
        &task,
        serde_json::to_vec(&serde_json::json!({
        "id":"expand-test", "width":3, "height":2, "frames":1, "gates":gates}))
        .unwrap(),
    )
    .unwrap();
    let programme = serde_json::json!({"task_id":"expand-test", "width":3, "height":2, "frames":1,
        "result":{"type":"r1", "instructions":[
            {"op":"ramp", "count":3, "first":[0,10,20], "step":[1,0,1]},
            {"op":"copy", "start":0, "count":3}]}});
    fs::write(&candidate, serde_json::to_vec(&programme).unwrap()).unwrap();
    let bin = env!("CARGO_BIN_EXE_gbr-glm-bench");
    let expected = Command::new(bin).arg("oracle").arg(&task).output().unwrap();
    let expanded = Command::new(bin)
        .arg("expand")
        .arg(&task)
        .arg(&candidate)
        .output()
        .unwrap();
    assert!(expected.status.success() && expanded.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&expected.stdout).unwrap(),
        serde_json::from_slice::<serde_json::Value>(&expanded.stdout).unwrap()
    );
    let mut bad = programme;
    bad["result"]["instructions"][1]["count"] = 4.into();
    fs::write(&candidate, serde_json::to_vec(&bad).unwrap()).unwrap();
    let rejected = Command::new(bin)
        .arg("expand")
        .arg(&task)
        .arg(&candidate)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    let boundary_gates = vec![serde_json::json!({"kind":"constant", "rgb":[1,2,3]}); 1024];
    let mut boundary = serde_json::json!({"id":"boundary", "width":1024, "height":1,
        "frames":1, "gates":boundary_gates});
    fs::write(&task, serde_json::to_vec(&boundary).unwrap()).unwrap();
    assert!(Command::new(bin)
        .arg("oracle")
        .arg(&task)
        .output()
        .unwrap()
        .status
        .success());
    boundary["width"] = 1025.into();
    boundary["gates"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"kind":"constant", "rgb":[1,2,3]}));
    fs::write(&task, serde_json::to_vec(&boundary).unwrap()).unwrap();
    assert!(!Command::new(bin)
        .arg("oracle")
        .arg(&task)
        .output()
        .unwrap()
        .status
        .success());
    fs::remove_dir_all(dir).unwrap();
}
