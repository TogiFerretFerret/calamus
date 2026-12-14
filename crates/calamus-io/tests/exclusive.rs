use calamus_io::FileDevice;
#[test]
fn exclusive_device_lock_and_release() {
    let path = std::env::temp_dir().join(format!("calamus-lock-{}-{}.db", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let device = FileDevice::create_new(&path, 4096).unwrap();
    assert!(FileDevice::open_existing(&path, 4096).is_err());
    drop(device);
    drop(FileDevice::open_existing(&path, 4096).unwrap());
    std::fs::remove_file(path).unwrap();
}
