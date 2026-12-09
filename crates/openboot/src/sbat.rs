//! SBAT metadata. shim refuses to start images without a `.sbat` section, and
//! uses the generation numbers here to revoke vulnerable releases.
//! See <https://github.com/rhboot/shim/blob/main/SBAT.md>.

const SBAT: &str = concat!(
    "sbat,1,SBAT Version,sbat,1,https://github.com/rhboot/shim/blob/main/SBAT.md\n",
    "openboot,1,openboot,openboot,",
    env!("CARGO_PKG_VERSION"),
    ",https://github.com/willothy/openboot\n",
);

const fn bytes<const N: usize>(s: &str) -> [u8; N] {
    let src = s.as_bytes();
    let mut out = [0u8; N];
    let mut i = 0;
    while i < N {
        out[i] = src[i];
        i += 1;
    }
    out
}

#[used]
#[unsafe(link_section = ".sbat")]
static SECTION: [u8; SBAT.len()] = bytes(SBAT);
