//! Test helpers shared by the sources' own `testing` modules, so none of
//! them depends on another source's.

use std::io::Write;

/// `bytes` gzipped, as the sources' servers send them.
pub fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(bytes).expect("in memory");
    e.finish().expect("in memory")
}
