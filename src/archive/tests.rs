use super::validate::normalize_tar_member_parts;
use super::*;
use crate::error::StrataBoxError;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use std::fs;
use std::io::Read;
use tar::EntryType;

#[test]
fn pack_dir_preserves_order_modes_empty_dirs_and_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir_all(tmp.path().join("empty_dir")).unwrap();
    fs::create_dir_all(tmp.path().join("nested")).unwrap();
    fs::write(tmp.path().join("b.txt"), b"beta").unwrap();
    fs::write(tmp.path().join("a.txt"), b"alpha").unwrap();
    fs::write(tmp.path().join("nested/script.sh"), b"#!/bin/sh\necho ok\n").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        fs::set_permissions(
            tmp.path().join("nested/script.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        symlink("a.txt", tmp.path().join("link_a")).unwrap();
    }

    let packed = pack_dir_to_tar_gz(tmp.path()).unwrap();
    let gz = GzDecoder::new(&packed[..]);
    let mut archive = tar::Archive::new(gz);

    let mut names = Vec::new();
    let mut script_mode = None;
    let mut symlink_target = None;
    let mut a_content = String::new();

    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().to_string_lossy().to_string();
        if path == "a.txt" {
            entry.read_to_string(&mut a_content).unwrap();
        } else if path == "nested/script.sh" {
            script_mode = Some(entry.header().mode().unwrap());
        } else if path == "link_a" {
            symlink_target = entry
                .link_name()
                .unwrap()
                .map(|p| p.to_string_lossy().to_string());
        }
        names.push(path);
    }

    assert_eq!(a_content, "alpha");
    assert!(names.iter().any(|n| n == "empty_dir" || n == "empty_dir/"));
    let pos_a = names.iter().position(|n| n == "a.txt").unwrap();
    let pos_b = names.iter().position(|n| n == "b.txt").unwrap();
    assert!(pos_a < pos_b, "entries should be sorted by name");

    #[cfg(unix)]
    {
        assert_eq!(script_mode.unwrap() & 0o777, 0o755);
        assert_eq!(symlink_target.as_deref(), Some("a.txt"));
    }
}

fn build_raw_tar<F>(gzip: bool, populate: F) -> Vec<u8>
where
    F: FnOnce(&mut tar::Builder<Vec<u8>>),
{
    let mut builder = tar::Builder::new(Vec::new());
    populate(&mut builder);
    let raw_tar = builder.into_inner().unwrap();
    if gzip {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        std::io::Write::write_all(&mut gz, &raw_tar).unwrap();
        gz.finish().unwrap()
    } else {
        raw_tar
    }
}

/// Build a raw 512-byte POSIX ustar header + padded data for malformed paths
/// (`../`, `/etc/passwd`, `a\b`) that `tar::Builder::append_data` refuses to emit.
fn craft_malicious_tar_bytes(
    name: &[u8],
    entry_type: u8,
    linkname: &[u8],
    mode: u32,
    data: &[u8],
) -> Vec<u8> {
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name);
    let mode_str = format!("{mode:07o}\0");
    header[100..108].copy_from_slice(mode_str.as_bytes());
    header[108..116].copy_from_slice(b"0000000\0");
    header[116..124].copy_from_slice(b"0000000\0");
    let size_str = format!("{:011o}\0", data.len());
    header[124..136].copy_from_slice(size_str.as_bytes());
    header[136..148].copy_from_slice(b"00000000000\0");
    header[148..156].copy_from_slice(b"        ");
    header[156] = entry_type;
    header[157..157 + linkname.len()].copy_from_slice(linkname);
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");

    let checksum: u32 = header.iter().map(|&b| b as u32).sum();
    let csum_str = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(csum_str.as_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    let rem = data.len() % 512;
    if rem != 0 {
        out.resize(out.len() + (512 - rem), 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

#[test]
fn safe_extract_handles_tar_gz_raw_tar_modes_hardlinks_and_safe_symlinks() {
    for gzip in [false, true] {
        let bytes = build_raw_tar(gzip, |b| {
            let mut dir_hdr = tar::Header::new_gnu();
            dir_hdr.set_entry_type(EntryType::Directory);
            dir_hdr.set_size(0);
            dir_hdr.set_mode(0o755);
            dir_hdr.set_cksum();
            b.append_data(&mut dir_hdr, "sub", std::io::empty())
                .unwrap();

            let mut file_hdr = tar::Header::new_gnu();
            file_hdr.set_entry_type(EntryType::Regular);
            file_hdr.set_size(5);
            file_hdr.set_mode(0o4755);
            file_hdr.set_cksum();
            b.append_data(&mut file_hdr, "sub/run.sh", &b"hello"[..])
                .unwrap();

            let mut hard_hdr = tar::Header::new_gnu();
            hard_hdr.set_entry_type(EntryType::Link);
            hard_hdr.set_size(0);
            hard_hdr.set_mode(0o644);
            hard_hdr.set_link_name("sub/run.sh").unwrap();
            hard_hdr.set_cksum();
            b.append_data(&mut hard_hdr, "hard_run.sh", std::io::empty())
                .unwrap();

            let mut sym_hdr = tar::Header::new_gnu();
            sym_hdr.set_entry_type(EntryType::Symlink);
            sym_hdr.set_size(0);
            sym_hdr.set_mode(0o777);
            sym_hdr.set_link_name("sub/run.sh").unwrap();
            sym_hdr.set_cksum();
            b.append_data(&mut sym_hdr, "sym_run.sh", std::io::empty())
                .unwrap();

            let mut dangling_hdr = tar::Header::new_gnu();
            dangling_hdr.set_entry_type(EntryType::Symlink);
            dangling_hdr.set_size(0);
            dangling_hdr.set_mode(0o777);
            dangling_hdr.set_link_name("sub/future.txt").unwrap();
            dangling_hdr.set_cksum();
            b.append_data(&mut dangling_hdr, "dangling_link", std::io::empty())
                .unwrap();
        });

        let dest = tempfile::tempdir().unwrap();
        safe_extract_tar_bytes(&bytes, dest.path()).unwrap();

        assert_eq!(fs::read(dest.path().join("sub/run.sh")).unwrap(), b"hello");
        assert_eq!(fs::read(dest.path().join("hard_run.sh")).unwrap(), b"hello");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dest.path().join("sub/run.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(mode, 0o755, "setuid bit must be stripped");
            assert_eq!(fs::read(dest.path().join("sym_run.sh")).unwrap(), b"hello");
            assert!(fs::symlink_metadata(dest.path().join("dangling_link"))
                .unwrap()
                .file_type()
                .is_symlink());
        }
    }
}

#[test]
fn safe_extract_blocks_zip_slip_absolute_backslash_special_files_and_escapes() {
    let traversal = craft_malicious_tar_bytes(b"../escape.txt", b'0', b"", 0o644, b"pwn");
    let dest = tempfile::tempdir().unwrap();
    assert!(matches!(
        safe_extract_tar_bytes(&traversal, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let abs = craft_malicious_tar_bytes(b"/etc/passwd", b'0', b"", 0o644, b"pwn");
    assert!(matches!(
        safe_extract_tar_bytes(&abs, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let backslash = craft_malicious_tar_bytes(b"sub\\evil.txt", b'0', b"", 0o644, b"pwn");
    assert!(matches!(
        safe_extract_tar_bytes(&backslash, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    assert!(matches!(
        normalize_tar_member_parts(b"good\0evil", "member path"),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    for ty in *b"634" {
        let special = craft_malicious_tar_bytes(b"devnode", ty, b"", 0o644, b"");
        assert!(matches!(
            safe_extract_tar_bytes(&special, dest.path()),
            Err(StrataBoxError::InvalidArgument { .. })
        ));
    }

    let abs_sym = craft_malicious_tar_bytes(b"link", b'2', b"/etc/passwd", 0o777, b"");
    assert!(matches!(
        safe_extract_tar_bytes(&abs_sym, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    let esc_sym = craft_malicious_tar_bytes(b"a/link", b'2', b"../../outside", 0o777, b"");
    assert!(matches!(
        safe_extract_tar_bytes(&esc_sym, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let esc_hard = craft_malicious_tar_bytes(b"hl", b'1', b"../outside", 0o644, b"");
    assert!(matches!(
        safe_extract_tar_bytes(&esc_hard, dest.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
}

#[cfg(unix)]
#[test]
fn safe_extract_blocks_preexisting_symlink_chained_escape_and_symlink_cycles() {
    use std::os::unix::fs::symlink;

    let outer = tempfile::tempdir().unwrap();
    let outside = outer.path().join("outside");
    let dest = outer.path().join("dest");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(&dest).unwrap();
    symlink(&outside, dest.join("escape")).unwrap();

    let tar_into_symlink = build_raw_tar(true, |b| {
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(EntryType::Regular);
        hdr.set_size(4);
        hdr.set_mode(0o644);
        hdr.set_cksum();
        b.append_data(&mut hdr, "escape/pwn.txt", &b"evil"[..])
            .unwrap();
    });
    assert!(matches!(
        safe_extract_tar_bytes(&tar_into_symlink, &dest),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    assert!(!outside.join("pwn.txt").exists());

    // Chained symlink escape where each individual link passes lexical depth checks,
    // but following `a/b/up -> ..` causes `up/../../../etc/passwd` to escape above `dest_root`.
    let chained = build_raw_tar(false, |b| {
        let mut h1 = tar::Header::new_gnu();
        h1.set_entry_type(EntryType::Symlink);
        h1.set_size(0);
        h1.set_mode(0o777);
        h1.set_link_name("..").unwrap();
        h1.set_cksum();
        b.append_data(&mut h1, "a/b/up", std::io::empty()).unwrap();

        let mut h2 = tar::Header::new_gnu();
        h2.set_entry_type(EntryType::Symlink);
        h2.set_size(0);
        h2.set_mode(0o777);
        h2.set_link_name("up/../../../etc/passwd").unwrap();
        h2.set_cksum();
        b.append_data(&mut h2, "a/b/escape", std::io::empty())
            .unwrap();
    });
    let dest_chain = tempfile::tempdir().unwrap();
    assert!(matches!(
        safe_extract_tar_bytes(&chained, dest_chain.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    assert!(fs::symlink_metadata(dest_chain.path().join("a/b/up")).is_err());
    assert!(fs::symlink_metadata(dest_chain.path().join("a/b/escape")).is_err());

    let cyclic = build_raw_tar(false, |b| {
        let mut h1 = tar::Header::new_gnu();
        h1.set_entry_type(EntryType::Symlink);
        h1.set_size(0);
        h1.set_mode(0o777);
        h1.set_link_name("b").unwrap();
        h1.set_cksum();
        b.append_data(&mut h1, "a", std::io::empty()).unwrap();

        let mut h2 = tar::Header::new_gnu();
        h2.set_entry_type(EntryType::Symlink);
        h2.set_size(0);
        h2.set_mode(0o777);
        h2.set_link_name("a").unwrap();
        h2.set_cksum();
        b.append_data(&mut h2, "b", std::io::empty()).unwrap();
    });
    let dest_cycle = tempfile::tempdir().unwrap();
    assert!(matches!(
        safe_extract_tar_bytes(&cyclic, dest_cycle.path()),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    assert!(fs::symlink_metadata(dest_cycle.path().join("a")).is_err());
    assert!(fs::symlink_metadata(dest_cycle.path().join("b")).is_err());

    // Hardlink targeting a pre-existing symlink is rejected before writing earlier archive members.
    let hl_outer = tempfile::tempdir().unwrap();
    let hl_secret = hl_outer.path().join("secret.txt");
    fs::write(&hl_secret, b"top-secret").unwrap();
    let hl_dest = hl_outer.path().join("dest");
    fs::create_dir_all(&hl_dest).unwrap();
    symlink(&hl_secret, hl_dest.join("pre_link")).unwrap();

    let hl_tar = build_raw_tar(false, |b| {
        let mut f_hdr = tar::Header::new_gnu();
        f_hdr.set_entry_type(EntryType::Regular);
        f_hdr.set_size(4);
        f_hdr.set_mode(0o644);
        f_hdr.set_cksum();
        b.append_data(&mut f_hdr, "innocent.txt", &b"data"[..])
            .unwrap();

        let mut l_hdr = tar::Header::new_gnu();
        l_hdr.set_entry_type(EntryType::Link);
        l_hdr.set_size(0);
        l_hdr.set_mode(0o644);
        l_hdr.set_link_name("pre_link").unwrap();
        l_hdr.set_cksum();
        b.append_data(&mut l_hdr, "steal.txt", std::io::empty())
            .unwrap();
    });
    assert!(matches!(
        safe_extract_tar_bytes(&hl_tar, &hl_dest),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    assert!(!hl_dest.join("innocent.txt").exists());
    assert!(!hl_dest.join("steal.txt").exists());
}
