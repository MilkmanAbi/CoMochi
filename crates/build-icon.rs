// Shared by the programs' build scripts (`include!`): gives each program the
// CoMochi icon. The icon file becomes a Windows resource file (.res), which
// the linker takes as it is, so no resource compiler or extra crate is needed
// and cross builds (arm64) work the same.
//
// The program's icon is resource 1, so a window class can load it with
// `LoadIconW(module, 1)`.

/// Writes `comochi.res` from `assets/comochi.ico` and links it into the
/// crate's programs.
fn embed_icon() {
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("../../assets/comochi.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let data = std::fs::read(&ico).expect("assets/comochi.ico");
    let res = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("comochi.res");
    std::fs::write(&res, icon_resources(&data)).expect("write comochi.res");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// One resource with a numbered type and name, padded to four bytes.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, body: &[u8]) {
    out.extend((body.len() as u32).to_le_bytes()); // data size
    out.extend(32u32.to_le_bytes()); // header size
    out.extend([0xFF, 0xFF]);
    out.extend(kind.to_le_bytes());
    out.extend([0xFF, 0xFF]);
    out.extend(name.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(flags.to_le_bytes());
    out.extend(0x0409u16.to_le_bytes()); // language: English (United States)
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(body);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// A .res file holding every image of an .ico file as an icon group named 1.
fn icon_resources(ico: &[u8]) -> Vec<u8> {
    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    assert!(u16_at(ico, 2) == 1, "not an icon file");
    let count = u16_at(ico, 4) as usize;
    // A .res file starts with an empty resource.
    let mut out = Vec::new();
    out.extend(0u32.to_le_bytes());
    out.extend(32u32.to_le_bytes());
    out.extend([0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend([0u8; 16]);
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes());
    group.extend((count as u16).to_le_bytes());
    for i in 0..count {
        let entry = &ico[6 + i * 16..6 + (i + 1) * 16];
        let size = u32_at(entry, 8) as usize;
        let offset = u32_at(entry, 12) as usize;
        let id = (i + 1) as u16;
        resource(&mut out, RT_ICON, id, 0x1010, &ico[offset..offset + size]);
        // Width, height, colours, reserved, planes, bits, size: as in the file.
        group.extend(&entry[..12]);
        group.extend(id.to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    out
}
