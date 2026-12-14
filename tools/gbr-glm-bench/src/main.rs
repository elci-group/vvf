use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};
use vvf_gbr::{protocol::*, sandbox, verification};

fn read(path: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(2 * MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 2 * MAX_RESPONSE_BYTES {
        return Err("input exceeds 1 MiB".into());
    }
    Ok(bytes)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("fixtures") if args.len() == 2 => {
            // Refuse overwrites so an evaluation corpus cannot be silently replaced.
            std::fs::create_dir_all(&args[1])?;
            for (id, gates, frames) in [
                ("constant-2x2-f1", vec![GateSpec::Constant { rgb: [12, 34, 56] }; 4], 1),
                ("temporal-2x2-f4", vec![GateSpec::Linear { first: [0, 255, 100], last: [255, 0, 103] }; 4], 4),
                ("boundary-2x2-f2", vec![GateSpec::Linear { first: [255, 0, 1], last: [0, 255, 0] }; 4], 2),
            ] {
                let task = Task { id: id.into(), width: 2, height: 2, frames, gates };
                task.oracle()?;
                let path = Path::new(&args[1]).join(format!("{id}.json"));
                let mut file = File::options().create_new(true).write(true).open(path)?;
                file.write_all(&serde_json::to_vec_pretty(&task)?)?;
            }
        }
        Some("oracle") if args.len() == 2 => {
            let task: Task = serde_json::from_slice(&read(&args[1])?)?;
            let result = Candidate { task_id: task.id.clone(), width: task.width, height: task.height,
                frames: task.frames, result: Representation::R0 { pixels: task.oracle()? } };
            println!("{}", serde_json::to_string(&result)?);
        }
        Some("replay") if args.len() == 3 || args.len() == 4 => {
            let task: Task = serde_json::from_slice(&read(&args[1])?)?;
            let candidate = parse_candidate(&read(&args[2])?)?;
            let base: Option<Vec<[u8; 3]>> = args.get(3).map(|p| read(p).and_then(|b| Ok(serde_json::from_slice(&b)?))).transpose()?;
            let result = verification::verify(&task, &candidate, base.as_deref())?;
            println!("{}", serde_json::to_string(&result)?);
            if !result.exact { return Err("candidate differs from canonical decoder".into()); }
        }
        Some("expand") if args.len() == 3 => {
            let task: Task = serde_json::from_slice(&read(&args[1])?)?;
            let candidate = parse_candidate(&read(&args[2])?)?;
            let pixels = sandbox::execute(&task, &candidate, None)?;
            // Materialisation is not an exactness certificate. The caller must still use V2.
            let expanded = Candidate { task_id: task.id, width: task.width, height: task.height,
                frames: task.frames, result: Representation::R0 { pixels } };
            println!("{}", serde_json::to_string(&expanded)?);
        }
        _ => return Err("usage: gbr-glm-bench fixtures DIR | oracle TASK | replay TASK CANDIDATE [BASE_RGB_JSON] | expand TASK CANDIDATE".into()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
