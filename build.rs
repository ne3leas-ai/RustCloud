fn main() {
    #[cfg(target_os = "windows")]
    {
        use std::path::Path;
        use std::process::Command;

        let rc_path = Path::new("assets/rustcloud.rc");
        let ico_path = Path::new("assets/icon.ico");
        if rc_path.exists() && ico_path.exists() {
            println!("cargo:rerun-if-changed=assets/rustcloud.rc");
            println!("cargo:rerun-if-changed=assets/icon.ico");

            let out_dir = std::env::var("OUT_DIR").unwrap();
            let obj_path = format!("{out_dir}/rustcloud_res.o");

            let windres_candidates = [
                "windres",
                r"C:\w64devkit\w64devkit\bin\windres.exe",
                r"C:\w64devkit\bin\windres.exe",
            ];
            for wr in windres_candidates {
                if let Ok(status) = Command::new(wr)
                    .args(["assets/rustcloud.rc", "-O", "coff", "-o", &obj_path])
                    .status()
                {
                    if status.success() {
                        println!("cargo:rustc-link-arg={obj_path}");
                        break;
                    }
                }
            }
        }
    }
}
