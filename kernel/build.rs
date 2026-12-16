use std::process::Command;
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = std::env::var("OUT_DIR").unwrap();
    let ld = if std::env::var("CARGO_FEATURE_NVIDIA").is_ok() {
        format!("{dir}/linker-nvidia.ld")
    } else {
        format!("{dir}/linker.ld")
    };
    println!("cargo:rustc-link-arg=-T{ld}");
    println!("cargo:rustc-link-arg=-znoexecstack");
    println!("cargo:rerun-if-changed={ld}");
    for f in ["vdso.rs", "vdso.lds", "link.ld", "build.sh"] { println!("cargo:rerun-if-changed={dir}/../vdso/{f}"); }
    let st = Command::new("sh").arg(format!("{dir}/../vdso/build.sh")).arg(format!("{out}/vdso.so"))
        .env_remove("RUSTFLAGS").env_remove("CARGO_ENCODED_RUSTFLAGS").status().expect("vdso build");
    assert!(st.success(), "vdso build failed");
    if std::env::var("CARGO_FEATURE_NVIDIA").is_ok() { nvidia(&dir, &out); }
    if std::env::var("CARGO_FEATURE_NVDRIVER").is_ok() { nvdriver(&dir, &out); }
    emit_git_hash(&dir);
}

fn emit_git_hash(dir: &str) {
    let git_dir = format!("{dir}/../.git");
    let head_path = format!("{git_dir}/HEAD");
    if let Ok(head) = std::fs::read_to_string(&head_path) {
        println!("cargo:rerun-if-changed={head_path}");
        if let Some(ref_rel) = head.trim().strip_prefix("ref: ") {
            let ref_path = format!("{git_dir}/{ref_rel}");
            if std::path::Path::new(&ref_path).exists() {
                println!("cargo:rerun-if-changed={ref_path}");
            }
        }
    }
    let hash = Command::new("git")
        .args(["-C", &format!("{dir}/.."), "rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=FERRITE_GIT_HASH={hash}");
}





fn nvdriver(dir: &str, out: &str) {
    let src = format!("{dir}/../build/nvdriver/src");
    assert!(std::path::Path::new(&src).exists(), "{src} missing: run scripts/fetch-nvdriver.sh");
    println!("cargo:rerun-if-changed={src}/common/abi/src");
    println!("cargo:rerun-if-changed={src}/nvidia/src");
    let rustc = std::env::var("RUSTC").unwrap();
    let target = std::env::var("TARGET").unwrap();
    let flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    for (name, root, ext) in [("nv_rs_abi", "common/abi/src/lib.rs", None), ("nv_rs_core", "nvidia/src/lib.rs", Some("nv_rs_abi"))] {
        let mut c = Command::new(&rustc);
        c.args(["--edition", "2024", "--crate-type", "rlib", "--crate-name", name, "--target", &target])
            
            .args(["-C", "opt-level=2", "-C", "overflow-checks=on", "-C", "panic=abort", "--cap-lints", "allow"])
            .args(flags.split('\x1f').filter(|f| !f.is_empty()))
            .args(["--out-dir", out, "-L", &format!("dependency={out}")])
            .arg(format!("{src}/{root}"))
            .env_remove("CARGO_ENCODED_RUSTFLAGS");
        if let Some(e) = ext { c.args(["--extern", &format!("{e}={out}/lib{e}.rlib")]); }
        assert!(c.status().expect("rustc for nvdriver").success(), "nvdriver: {name} failed to compile");
    }
    println!("cargo:rustc-link-search=crate={out}");
}



fn nvidia(dir: &str, out: &str) {
    let nv_obj = format!("{dir}/../build/nvidia/src/src/nvidia/_out/Linux_x86_64/nv-kernel.o");
    assert!(std::path::Path::new(&nv_obj).exists(), "{nv_obj} missing: run scripts/fetch-nvidia.sh and build it");
    let kms_src = format!("{dir}/../build/nvidia/src/src/nvidia-modeset/_out/Linux_x86_64/nv-modeset-kernel.o");
    assert!(std::path::Path::new(&kms_src).exists(), "{kms_src} missing: build src/nvidia-modeset");
    println!("cargo:rerun-if-changed={nv_obj}");
    println!("cargo:rerun-if-changed={kms_src}");

    
    
    let kms_obj = format!("{out}/nv-modeset-kernel.o");
    let oc = Command::new("objcopy")
        .args(["--localize-symbol=nvstatusToString", &kms_src, &kms_obj])
        .status()
        .expect("objcopy nv-modeset-kernel.o");
    assert!(oc.success(), "objcopy nv-modeset-kernel.o failed");

    println!("cargo:rustc-link-arg={nv_obj}");
    println!("cargo:rustc-link-arg={kms_obj}");

    
    
    let mut defined = std::collections::BTreeSet::<String>::new();
    for obj in [&nv_obj, &kms_obj] {
        let nm = Command::new("nm").args(["--defined-only", "-g", obj]).output().expect("nm defined");
        for line in String::from_utf8_lossy(&nm.stdout).lines() {
            if let Some(sym) = line.split_whitespace().last() {
                defined.insert(sym.to_string());
            }
        }
    }

    let mut undef = std::collections::BTreeSet::<String>::new();
    for obj in [&nv_obj, &kms_obj] {
        let nm = Command::new("nm").args(["-u", obj]).output().expect("nm undef");
        for line in String::from_utf8_lossy(&nm.stdout).lines() {
            let sym = line.split_whitespace().last().unwrap_or("");
            if sym.is_empty()
                || sym.starts_with("__x86_indirect_thunk_")
                || sym == "__x86_return_thunk"
                || sym == "memcpy"
                || sym == "memset"
                || sym == "memmove"
                || sym == "memcmp"
                || defined.contains(sym)
            {
                continue;
            }
            undef.insert(sym.to_string());
        }
    }

    let mut s = String::from(".text\n");
    for (i, sym) in undef.iter().enumerate() {
        s += &format!(".weak {sym}\n.type {sym},@function\n{sym}:\n  lea .Lnvname{i}(%rip), %rdi\n  jmp nv_missing\n");
        s += &format!(".section .rodata\n.Lnvname{i}: .asciz \"{sym}\"\n.text\n");
    }
    let stubs_s = format!("{out}/nv_stubs.s");
    let stubs_o = format!("{out}/nv_stubs.o");
    std::fs::write(&stubs_s, s).unwrap();
    let cc = std::env::var("HOST_CC").unwrap_or_else(|_| "cc".into());
    let as_st = Command::new(&cc)
        .args(["-c", "-mcmodel=kernel", "-o", &stubs_o, &stubs_s])
        .env_remove("CFLAGS")
        .status()
        .expect("cc nv_stubs.s");
    assert!(as_st.success(), "nv_stubs.s failed to assemble");
    println!("cargo:rustc-link-arg={stubs_o}");

    
    
    
    
    let nv = format!("{dir}/../build/nvidia/src");
    let probe_dir = format!("{dir}/src/nvidia/probe"); 
    let units = [
        ("layout.c", vec![
            probe_dir.clone(),
            format!("{nv}/kernel-open/common/inc"),
            format!("{nv}/kernel-open/nvidia-modeset"),
            format!("{nv}/kernel-open/nvidia-drm"),
            format!("{nv}/kernel-open/nvidia-uvm"),
            format!("{nv}/src/common/inc"),
            format!("{nv}/src/nvidia/arch/nvalloc/unix/include"),
        ]),
        ("probe/rmapi.c", vec![probe_dir.clone(), format!("{nv}/src/common/sdk/nvidia/inc")]),
    ];
    
    
    for f in ["layout.c", "probe/rmapi.c", "probe/probe.h", "probe/drm/drm.h"] {
        println!("cargo:rerun-if-changed={dir}/src/nvidia/{f}");
    }
    println!("cargo:rerun-if-changed={nv}/src/common/inc/nvUnixVersion.h");
    let mut objs = Vec::new();
    for (src, incs) in &units {
        let obj = format!("{out}/nv_probe_{}.o", objs.len());
        let mut c = Command::new(&cc);
        c.args(["-c", "-std=gnu11", "-DNVRM", "-DNV_DRM_FREEBSD_LKPI", "-o", &obj]);
        for i in incs {
            c.arg("-I").arg(i);
        }
        let st = c.arg(format!("{dir}/src/nvidia/{src}"))
            .env_remove("CFLAGS")
            .status()
            .expect("host cc for the NVIDIA layout probe");
        assert!(st.success(), "src/nvidia/{src} failed to compile against {nv}");
        objs.push(obj);
    }
    let probe = format!("{out}/nv_layout_probe");
    let st = Command::new(&cc).arg("-o").arg(&probe).args(&objs).env_remove("LDFLAGS").status().expect("link probe");
    assert!(st.success(), "the NVIDIA layout probe failed to link");
    let o = Command::new(&probe).output().expect("run nv_layout_probe");
    assert!(o.status.success());
    let layout = String::from_utf8(o.stdout).unwrap();
    let want = format!("pub const NV_VERSION: &str = \"{NV_VERSION}\";");
    assert!(
        layout.lines().any(|l| l == want),
        "build/nvidia/src is not NVIDIA {NV_VERSION}: run scripts/fetch-nvidia.sh and rebuild nv-kernel.o and nv-modeset-kernel.o",
    );
    std::fs::write(format!("{out}/nv_layout.rs"), layout).unwrap();
}




const NV_VERSION: &str = "620.73.04";
