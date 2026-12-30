use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/kolibri.ico");
    let manifest = std::env::current_dir().unwrap().join("app.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest.display());
    let res = Path::new(&std::env::var("OUT_DIR").unwrap()).join("icon.res");
    std::fs::write(&res, icon_resource(&std::fs::read("assets/kolibri.ico").unwrap())).unwrap();
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

/// Turns an .ico file into a .res file the linker takes: every picture as RT_ICON (3), the directory as RT_GROUP_ICON (14).
fn icon_resource(ico: &[u8]) -> Vec<u8> {
    fn add(out: &mut Vec<u8>, kind: u32, id: u32, data: &[u8]) {
        out.extend((data.len() as u32).to_le_bytes());
        for v in [32, 0xFFFF | kind << 16, 0xFFFF | id << 16, 0, 0x1010, 0, 0] { out.extend(v.to_le_bytes()); }
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    add(&mut out, 0, 0, &[]);
    let mut group = ico[..6].to_vec();
    for i in 0..ico[4] as usize {
        let entry = 6 + 16 * i;
        let (size, start) = (number(entry + 8), number(entry + 12));
        add(&mut out, 3, i as u32 + 1, &ico[start..start + size]);
        group.extend(&ico[entry..entry + 12]);
        group.extend((i as u16 + 1).to_le_bytes());
    }
    add(&mut out, 14, 1, &group);
    out
}
