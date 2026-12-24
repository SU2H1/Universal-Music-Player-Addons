//! The add-on carries its data files (made by prepare.py).  Without them the crate still
//! builds, so its tests of everything else run; a release sets UMP_KARAOKE_DATA=required.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(karaoke_data)");
    println!("cargo:rerun-if-changed=data/model.bin");
    println!("cargo:rerun-if-changed=data/ear.bin");
    println!("cargo:rerun-if-changed=data/heights.bin");
    println!("cargo:rerun-if-changed=data/speech.bin");
    println!("cargo:rerun-if-changed=data/readings.bin");
    println!("cargo:rerun-if-env-changed=UMP_KARAOKE_DATA");
    let there = ["data/model.bin", "data/ear.bin", "data/heights.bin", "data/speech.bin", "data/readings.bin"].iter().all(|f| std::path::Path::new(f).is_file());
    if there {
        println!("cargo:rustc-cfg=karaoke_data");
    } else if std::env::var("UMP_KARAOKE_DATA").as_deref() == Ok("required") {
        panic!("data/model.bin, data/ear.bin, data/heights.bin, data/speech.bin or data/readings.bin is missing: run prepare.py first");
    } else {
        println!("cargo:warning=built without its data: run addons/karaoke/prepare.py for the singer's removal and the readings");
    }
}
