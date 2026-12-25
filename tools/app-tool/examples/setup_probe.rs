//! Disposable first-run smoke fixture only. Fixed credentials are not device keys.
//! Reads a stopped/copied test image; the production CLI exposes no such command.
use gen_apps::ApplicationManager;
use gen_host::FileDisk;
use gen_runtime::Runtime;
use std::io::Write;

fn main() {
    let path = std::env::args().nth(1).expect("fixture snapshot");
    assert_eq!(
        std::path::Path::new(&path).file_name().unwrap(),
        "setup-snapshot.img"
    );
    let mut runtime = Runtime::mount(FileDisk::open(path).unwrap()).unwrap();
    let mut manager = ApplicationManager::new();
    let mut credential = match runtime.projection().method {
        gen_system::credential::Method::Pin => b"87654321".to_vec(),
        gen_system::credential::Method::Pattern => vec![0, 1, 2, 5, 4, 3],
        _ => panic!("unsupported fixture credential"),
    };
    runtime.unlock(&mut manager, &mut credential, 0).unwrap();
    assert!(!runtime.setup_complete());
    let code = runtime.pending_recovery().unwrap();
    std::io::stdout().write_all(&code[66..]).unwrap();
}
