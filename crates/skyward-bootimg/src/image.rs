use abootimg_oxide::{binrw::io::Cursor, Header, HeaderV3};
use anyhow::{anyhow, Context, Result};
use std::fs;
use std::path::Path;

/// A boot image, header version 0-2 (v2: Coolpad X60 / MT6768, page 2048,
/// gzip newc ramdisk) or version 3-4 (`boot`, `init_boot`, `recovery`),
/// split into its header, kernel, ramdisk, and the sections that follow the
/// ramdisk of a v0-v2 image (second bootloader, recovery DTBO, DTB), kept
/// page-aligned as they were.
pub struct BootImage {
    pub header: Header,
    pub kernel: Vec<u8>,
    pub ramdisk: Vec<u8>,
    /// Only a v0-v2 image has one: the bytes from the end of the ramdisk's
    /// last page up to `HeaderV0::boot_image_size()`.
    pub tail: Vec<u8>,
}

fn section(bytes: &[u8], at: usize, len: u32, what: &str) -> Result<Vec<u8>> {
    let end = at + len as usize;
    bytes.get(at..end).map(<[u8]>::to_vec).ok_or_else(|| anyhow!("{what} runs past the end of the image"))
}

fn pad(out: &mut Vec<u8>, page: usize) {
    out.resize(out.len().div_ceil(page) * page, 0);
}

/// The page size of a v3/v4 boot image: fixed by the specification.
const V3_PAGE: usize = 4096;

impl BootImage {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = fs::read(path).with_context(|| format!("read {}", path.display()))?;
        BootImage::parse(&bytes).with_context(|| format!("read {}", path.display()))
    }

    /// The image `bytes` hold, as a partition holds it: the image, then
    /// whatever fills the partition after it.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let header = Header::parse(&mut Cursor::new(bytes)).context("header")?;
        match &header {
            Header::V3(h) => {
                let kernel = section(bytes, HeaderV3::kernel_position(), h.kernel_size, "kernel")?;
                let ramdisk = section(bytes, h.ramdisk_position(), h.ramdisk_size, "ramdisk")?;
                Ok(BootImage { header, kernel, ramdisk, tail: Vec::new() })
            }
            Header::V0(h) => {
                let kernel = section(bytes, h.kernel_position(), h.kernel_size, "kernel")?;
                let ramdisk = section(bytes, h.ramdisk_position(), h.ramdisk_size, "ramdisk")?;
                let page = h.page_size as usize;
                anyhow::ensure!(page != 0, "the header names a page size of 0");
                let tail_at = h.ramdisk_position() + (h.ramdisk_size as usize).div_ceil(page) * page;
                let end = h.boot_image_size();
                let tail = bytes
                    .get(tail_at..end)
                    .map(<[u8]>::to_vec)
                    .ok_or_else(|| anyhow!("the sections after the ramdisk run past the end of the image"))?;
                Ok(BootImage { header, kernel, ramdisk, tail })
            }
        }
    }

    /// The image with sizes taken from its parts. A version 4 header keeps its
    /// version but carries no boot signature; unlocked bootloaders do not ask
    /// for one. A v0-v2 image is laid out again with its own page size and
    /// keeps the sections after its ramdisk.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        match &self.header {
            Header::V3(header) => {
                let mut header = header.clone();
                header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
                header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
                header.v4_signature_size = header.v4_signature_size.map(|_| 0);
                Header::V3(header).write(&mut out).context("write header")?;
                pad(&mut out, V3_PAGE);
                out.extend_from_slice(&self.kernel);
                pad(&mut out, V3_PAGE);
                out.extend_from_slice(&self.ramdisk);
                pad(&mut out, V3_PAGE);
            }
            Header::V0(header) => {
                let mut header = header.clone();
                header.kernel_size = u32::try_from(self.kernel.len()).context("kernel size")?;
                header.ramdisk_size = u32::try_from(self.ramdisk.len()).context("ramdisk size")?;
                let page = header.page_size as usize;
                anyhow::ensure!(page != 0, "the header names a page size of 0");
                Header::V0(header).write(&mut out).context("write header")?;
                pad(&mut out, page);
                out.extend_from_slice(&self.kernel);
                pad(&mut out, page);
                out.extend_from_slice(&self.ramdisk);
                pad(&mut out, page);
                out.extend_from_slice(&self.tail);
            }
        }
        Ok(out)
    }

    /// Whether the image carries a v0-v2 header (gzip newc ramdisk, page
    /// size from the header) rather than a v3/v4 one.
    pub fn is_old_header(&self) -> bool {
        matches!(self.header, Header::V0(_))
    }
}
