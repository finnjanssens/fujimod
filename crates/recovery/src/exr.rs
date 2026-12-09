use crate::{
    image::{self, File, Packaging, Plan, Result, require},
    xp4,
};
use serde::{Deserialize, Serialize};
pub(super) mod sd_loader;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exr {
    pub open: u32,
    pub read: u32,
    pub filesystem: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware_transport: Option<crate::exr_firmware::Transport>,
}
pub fn stage(api: &Exr, ram: &[u8]) -> Result<Vec<u8>> {
    require(
        !ram.is_empty() && ram.len() < 0x40000000,
        "Invalid EXR RAM extent",
    )?;
    require(
        api.open & 3 == 0
            && api.read & 3 == 0
            && (0x80000000..0x80002000).contains(&api.open)
            && (0x80000000..0x80002000).contains(&api.read)
            && api.filesystem == 0xfff00000,
        "EXR filesystem ABI differs",
    )?;
    let loader = &sd_loader::LAYOUT.stage;
    let mut bytes = loader.bytes().to_vec();
    for (i, value) in [
        api.open,
        api.read,
        api.filesystem,
        ram.len() as u32,
        xp4::crc32(ram),
    ]
    .into_iter()
    .enumerate()
    {
        image::put(&mut bytes, loader.config + i * 4, value)?;
    }
    // The loader refuses a file whose size differs from the length it was
    // given. The card's file also carries the update namespace, which the
    // runtime reads from the card and the loader never loads, so the file is
    // longer than the image: accept a file that is at least that long.
    require(
        image::word(&bytes, SIZE_CHECK_BRANCH)? == SIZE_CHECK_EQUAL,
        "EXR loader size check differs",
    )?;
    image::put(
        &mut bytes,
        SIZE_CHECK_BRANCH,
        SIZE_CHECK_AT_LEAST,
    )?;
    // The loader reads in 32 KiB chunks and stops unless the ROM's reply
    // carries exactly that many bytes. A ROM that delivers less per read
    // leaves the loader waiting for a count that never comes.
    require(
        image::word(&bytes, CHUNK_COMPARE)? == CHUNK_COMPARE_32K
            && image::word(&bytes, CHUNK_LIMIT)? == CHUNK_LIMIT_32K,
        "EXR loader chunk size differs",
    )?;
    image::put(&mut bytes, CHUNK_COMPARE, CHUNK_COMPARE_16K)?;
    image::put(&mut bytes, CHUNK_LIMIT, CHUNK_LIMIT_16K)?;
    require(
        bytes.len() < 0x10000,
        "EXR first read truncates sizes above 65535",
    )?;
    Ok(bytes)
}

/// The loader's branch on the file size against the configured length. It
/// sits in the first stage, which the ROM copies to SRAM.
const SIZE_CHECK_BRANCH: usize = 0x84;
/// `beq`: the file size must equal the configured length.
const SIZE_CHECK_EQUAL: u32 = 0x0a00_0021;
/// `bhs`: the file size may be greater, which the card's namespace needs.
const SIZE_CHECK_AT_LEAST: u32 = 0x1a00_0021;

/// The loader's chunk size, in the first stage: a compare against the
/// remaining length and the load that caps it.
const CHUNK_COMPARE: usize = 0xa4;
const CHUNK_LIMIT: usize = 0xa8;
/// 32 KiB, the chunk size the loader was compiled with.
const CHUNK_COMPARE_32K: u32 = 0xe358_0902;
const CHUNK_LIMIT_32K: u32 = 0x23a0_8902;
/// 16 KiB.
const CHUNK_COMPARE_16K: u32 = 0xe358_0901;
const CHUNK_LIMIT_16K: u32 = 0x23a0_8901;
pub fn package(
    api: &Exr,
    header: &Packaging,
    inverted: &[u8],
    plan: &Plan,
    mut ram: Vec<u8>,
) -> Result<Vec<File>> {
    require(
        plan.entry == 0 && header.entry == 0 && header.load_address == 0,
        "EXR handoff differs",
    )?;
    let system = header.header(inverted)?;
    require(system.len() == 512, "EXR requires a 512-byte FFSYS header")?;
    require(
        header.header_filename == "ffsys.bin" && header.image_filename == "ffboot.bin",
        "EXR ROM filenames differ",
    )?;
    let storage = api
        .firmware_transport
        .as_ref()
        .map(|transport| transport.install(api, inverted, plan, &mut ram))
        .transpose()?;
    // The loader loads the image and enters it; the namespace stays on the card
    // for the runtime's indexed reader to open. The loader is told the image's
    // length and checksum, not the file's.
    let boot = stage(api, &ram)?;
    if let Some(storage) = storage {
        ram.resize((ram.len() + 3) & !3, 0);
        ram.extend_from_slice(&storage);
    }
    let files = vec![
        File::new("ffsys.bin", system)?,
        File::new("ffboot.bin", boot)?,
        File::new("ffuser.bin", ram)?,
    ];
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stage_configuration_uses_full_payload_size_and_crc_and_u16_boot_extent() {
        let api = Exr {
            open: 0x80001a74,
            read: 0x80001b38,
            filesystem: 0xfff00000,
            firmware_transport: None,
        };
        let payload = vec![0x35; 70001];
        let bytes = stage(&api, &payload).unwrap();
        assert!(bytes.len() < 0x10000);
        let config = sd_loader::LAYOUT.stage.config;
        assert_eq!(image::word(&bytes, config + 12).unwrap(), 70001);
        assert_eq!(
            image::word(&bytes, config + 16).unwrap(),
            xp4::crc32(&payload)
        );
        assert!(stage(&api, &[]).is_err());
        assert!(stage(&Exr { read: 0, ..api }, &payload).is_err());
    }
    #[test]
    fn stage_accepts_a_file_longer_than_the_image() {
        let api = Exr {
            open: 0x80001a74,
            read: 0x80001b38,
            filesystem: 0xfff00000,
            firmware_transport: None,
        };
        let payload = vec![0x35; 70001];
        let bytes = stage(&api, &payload).unwrap();
        assert_eq!(
            image::word(&bytes, SIZE_CHECK_BRANCH).unwrap(),
            SIZE_CHECK_AT_LEAST
        );
        // the loader still reads and checks the image it was given
        let config = sd_loader::LAYOUT.stage.config;
        assert_eq!(image::word(&bytes, config + 12).unwrap(), 70001);
    }
}
