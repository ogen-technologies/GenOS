//! Bounded Linux CPU reference. Host execution never establishes OGEN admission.
#[cfg(test)]
#[path = "../../../kernel/src/arch/x86_64/inference_plan.rs"]
mod native_page_plan;
use gen_inference::{INPUT_BYTES, OUTPUT_BYTES, model};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "input unavailable")?;
    let info = file.metadata().map_err(|_| "input metadata")?;
    if !info.is_file() || info.len() > limit as u64 {
        return Err("input type/bound".into());
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "input read")?;
    if data.len() as u64 != info.len() {
        return Err("input changed".into());
    }
    Ok(data)
}
fn digest(path: &Path, expected: u64) -> Result<String, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "model unavailable")?;
    let before = file.metadata().map_err(|_| "model metadata")?;
    if !before.is_file() || before.len() != expected {
        return Err("model type/size differs".into());
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut bytes = 0;
    loop {
        let n = file.read(&mut buffer).map_err(|_| "model read")?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > expected {
            return Err("model grew".into());
        }
        hash.update(&buffer[..n]);
    }
    if bytes != expected
        || file
            .metadata()
            .map_err(|_| "model metadata")?
            .modified()
            .ok()
            != before.modified().ok()
    {
        return Err("model changed".into());
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
struct Private(Vec<u8>);
impl Drop for Private {
    fn drop(&mut self) {
        gen_inference::erase_private_bytes(&mut self.0);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 2 && args[0] == "verify-capsule" {
        let bytes = read(Path::new(&args[1]), gen_inference::IMAGE_BYTES as usize)?;
        let image =
            gen_inference::capsule::Image::parse(&bytes).map_err(|_| "capsule ELF rejected")?;
        println!(
            "{}",
            serde_json::json!({"static_capsule_valid":true,"sha256":format!("{:x}",Sha256::digest(&bytes)),"segments":image.count,"native_ogen_admitted":false})
        );
        return Ok(());
    }
    if args.len() != 2 || (args[0] != "verify-model" && args[0] != "run-fixture") {
        return Err("Usage: gen-inference-lab verify-model|run-fixture MODEL".into());
    }
    let model_path = Path::new(&args[1]);
    if digest(model_path, model::QWEN_BYTES)? != model::QWEN_SHA256 {
        return Err("model SHA-256 differs".into());
    }
    if args[0] == "verify-model" {
        println!("{{\"model_verified\":true,\"native_ogen_admitted\":false}}");
        return Ok(());
    }
    let binary = root().join("target/native-inference/ogen-llama-capsule");
    let metadata: serde_json::Value =
        serde_json::from_slice(&read(&binary.with_extension("json"), 16384)?)
            .map_err(|_| "capsule manifest")?;
    let image = read(&binary, gen_inference::IMAGE_BYTES as usize)?;
    let parsed =
        gen_inference::capsule::Image::parse(&image).map_err(|e| format!("capsule ELF: {e:?}"))?;
    if metadata["engine"]["commit"] != model::LLAMA_COMMIT
        || metadata["image_sha256"] != format!("{:x}", Sha256::digest(&image))
        || metadata["image_bytes"] != image.len() as u64
        || metadata["threads"] != 1
    {
        return Err("capsule provenance mismatch".into());
    }
    let mut input = gen_inference::worker::Worker::new();
    let ticket=input.begin(b"<|im_start|>system\nReturn JSON only. Exact shape: {\"schema\":1,\"kind\":\"tools\",\"calls\":[{\"tool\":\"os.navigate\",\"intention\":\"Open settings\",\"args\":{\"screen\":\"settings\"}}]}<|im_end|>\n<|im_start|>user\nOpen settings.<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n",1).map_err(|_|"fixture input")?;
    assert!(input.input(ticket, 1).unwrap().len() < INPUT_BYTES);
    let started = Instant::now();
    let mut child = Command::new(&binary)
        .arg(model_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "capsule spawn")?;
    let mut pipe = child.stdout.take().ok_or("capsule stdout")?;
    let reader = thread::spawn(move || {
        let mut out = Private(Vec::with_capacity(OUTPUT_BYTES + 48));
        pipe.by_ref()
            .take((OUTPUT_BYTES + 49) as u64)
            .read_to_end(&mut out.0)
            .map(|_| out)
    });
    child
        .stdin
        .take()
        .ok_or("capsule stdin")?
        .write_all(input.input(ticket, 1).unwrap())
        .map_err(|_| "capsule stdin write")?;
    input.clear();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|_| "capsule wait")? {
            break status;
        }
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err("capsule deadline; process retired".into());
        }
        thread::sleep(Duration::from_millis(10));
    };
    let output = reader
        .join()
        .map_err(|_| "capsule reader")?
        .map_err(|_| "capsule output")?;
    let report = parse_report(&output.0)?;
    if !status.success() || report.status != 0 {
        return Err("native engine failure".into());
    }
    let report = serde_json::json!({"schema":1,"scope":"linux-host-cpu-reference","model_sha256":model::QWEN_SHA256,"engine_commit":model::LLAMA_COMMIT,"image_sha256":metadata["image_sha256"],"elf_segments":parsed.count,"tokens":report.tokens,"output_bytes":report.bytes,"load_us":report.load_us,"prefill_us":report.prefill_us,"decode_us":report.decode_us,"wall_ms":started.elapsed().as_millis(),"private_text_recorded":false,"microphone_used":false,"native_ogen_admitted":false});
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(())
}
#[derive(Debug)]
struct Report {
    status: u32,
    tokens: u32,
    bytes: u32,
    load_us: u64,
    prefill_us: u64,
    decode_us: u64,
}
fn parse_report(bytes: &[u8]) -> Result<Report, String> {
    if bytes.len() < 48 || bytes.len() > OUTPUT_BYTES + 48 {
        return Err("worker frame bounds".into());
    }
    let u32at = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u64at = |at| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    if u32at(0) != 0x4649474f
        || u32at(4) != 1
        || u32at(20) != 0
        || u32at(8) > 2
        || u32at(12) > 128
        || u32at(16) as usize != bytes.len() - 48
        || std::str::from_utf8(&bytes[48..]).is_err()
    {
        return Err("worker frame contract".into());
    }
    Ok(Report {
        status: u32at(8),
        tokens: u32at(12),
        bytes: u32at(16),
        load_us: u64at(24),
        prefill_us: u64at(32),
        decode_us: u64at(40),
    })
}
fn main() {
    if let Err(error) = run() {
        eprintln!("inference-lab: {error}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_are_closed_and_bounded() {
        let mut data = vec![0; 48];
        data[..4].copy_from_slice(&0x4649474fu32.to_le_bytes());
        data[4..8].copy_from_slice(&1u32.to_le_bytes());
        parse_report(&data).unwrap();
        for cut in 0..48 {
            assert!(parse_report(&data[..cut]).is_err());
        }
        for at in [0, 4, 20, 16] {
            let mut bad = data.clone();
            bad[at] = 255;
            assert!(parse_report(&bad).is_err());
        }
        let mut bad = data.clone();
        bad[12] = 128;
        assert!(parse_report(&bad).is_ok());
        bad[12] = 129;
        assert!(parse_report(&bad).is_err());
    }
}
