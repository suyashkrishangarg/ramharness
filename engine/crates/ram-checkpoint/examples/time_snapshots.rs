//! How long snapshots of a folder take: `time_snapshots <folder>`.
#![allow(clippy::expect_used)]
fn main() {
    let folder = std::env::args().nth(1).expect("a folder");
    let root = tempfile::tempdir().expect("tempdir");
    let store = ram_checkpoint::CheckpointStore::open(folder, root.path()).expect("open");
    for name in ["first", "second", "third"] {
        let start = std::time::Instant::now();
        let made = store.create(name).expect("create");
        println!("{name}: {} files in {:?}", made.files, start.elapsed());
    }
}
