//! The `ryucad.mesh.1` and `ryucad.mesh.2` display mesh encodings (ryueda
//! 19.F, design 1361): their constants, the byte writer ryucad's encoder
//! uses, an encoder of decoded bodies, and the checked decoder. Moved
//! here from ryucad, unchanged byte for byte, so ryueda and its app read
//! ryucad's meshes without depending on the kernel; ryucad re-exports
//! them under their old paths.
//!
//! The layout is documented on ryucad's `mesh::encode` and
//! `mesh::encode_compact`.

use serde_json::Value;

/// Why bytes are not mesh data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshError {
    pub why: String,
}

impl std::fmt::Display for MeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad {ENCODING} data: {}", self.why)
    }
}

impl std::error::Error for MeshError {}

type Result<T> = core::result::Result<T, MeshError>;

/// The binary encoding's name and magic.
pub const ENCODING: &str = "ryucad.mesh.1";
/// The compact encoding: `ryucad.mesh.1`'s layout with indices in two
/// bytes where they fit and normals in four ([`encode_compact`]).
pub const COMPACT: &str = "ryucad.mesh.2";
pub const MAGIC: &[u8; 4] = b"RYMS";
pub const VERSION: u32 = 1;
pub const COMPACT_VERSION: u32 = 2;

/// Whether indices into `n` items need four bytes: two hold up to 65,536.
pub fn wide(n: usize) -> bool {
    n > 1 << 16
}

/// `v` in `[-1, 1]` as an `i16`, to the nearest of 65,535 steps.
fn snorm(v: f64) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn sign(v: f64) -> f64 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// A unit normal in two `i16`s, octahedrally: projected onto the
/// octahedron `|x| + |y| + |z| = 1`, the lower half folded out over the
/// upper. Decoded ([`unoct`]) it turns by at most about 1e-4 rad.
pub fn oct(n: [f64; 3]) -> [i16; 2] {
    let s = n[0].abs() + n[1].abs() + n[2].abs();
    let (x, y) = (n[0] / s, n[1] / s);
    if n[2] < 0.0 {
        [
            snorm((1.0 - y.abs()) * sign(x)),
            snorm((1.0 - x.abs()) * sign(y)),
        ]
    } else {
        [snorm(x), snorm(y)]
    }
}

/// The unit normal [`oct`] encoded.
pub fn unoct(e: [i16; 2]) -> [f32; 3] {
    let (x, y) = (f32::from(e[0]) / 32767.0, f32::from(e[1]) / 32767.0);
    let z = 1.0 - x.abs() - y.abs();
    let (x, y) = if z < 0.0 {
        let s = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        ((1.0 - y.abs()) * s(x), (1.0 - x.abs()) * s(y))
    } else {
        (x, y)
    };
    let l = (x * x + y * y + z * z).sqrt();
    [x / l, y / l, z / l]
}

/// A stable name as 16 bytes.
pub fn name_bytes(hex: &str) -> [u8; 16] {
    u128::from_str_radix(hex, 16)
        .expect("names are hex")
        .to_be_bytes()
}

/// Little-endian bytes, as the encodings write them.
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, x: u8) {
        self.0.push(x);
    }
    pub fn u16(&mut self, x: u16) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    pub fn u32(&mut self, x: u32) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    pub fn f32(&mut self, x: f32) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    pub fn f64(&mut self, x: f64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    pub fn str16(&mut self, s: &str) {
        self.u16(s.len() as u16);
        self.0.extend_from_slice(s.as_bytes());
    }
    pub fn str32(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
    }
    pub fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).expect("fewer than 2^32 items"));
    }
    /// An index, in two bytes unless `wide`.
    pub fn index(&mut self, i: u32, wide: bool) {
        if wide {
            self.u32(i);
        } else {
            self.u16(u16::try_from(i).expect("an index that fits"));
        }
    }
}

/// One body of a decoded `ryucad.mesh.1` or `ryucad.mesh.2`.
#[derive(Clone, Debug, PartialEq)]
pub struct WireBody {
    pub feature: String,
    pub hash: String,
    /// The mesh, or the error (as JSON) why there is none.
    pub mesh: core::result::Result<WireMesh, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WireMesh {
    pub origin: [f64; 3],
    pub chord: f64,
    pub angle: f64,
    pub positions: Vec<[f32; 3]>,
    pub corners: Vec<(u32, [f32; 3])>,
    pub triangles: Vec<[u32; 3]>,
    pub faces: Vec<WireFace>,
    pub edges: Vec<([u8; 16], Vec<u32>)>,
    pub vertices: Vec<([u8; 16], u32)>,
    pub faults: Vec<([u8; 16], String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WireFace {
    pub name: [u8; 16],
    pub corners: (u32, u32),
    pub triangles: (u32, u32),
}

/// The 32 hex digits of a 16-byte name.
pub fn name_hex(name: &[u8; 16]) -> String {
    format!("{:032x}", u128::from_be_bytes(*name))
}

struct Reader<'a>(&'a [u8]);

fn corrupt(why: &str) -> MeshError {
    MeshError {
        why: why.to_owned(),
    }
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(corrupt("truncated"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("2 bytes"),
        ))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(
            self.take(8)?.try_into().expect("8 bytes"),
        ))
    }
    /// An index, two bytes unless `wide`.
    fn index(&mut self, wide: bool) -> Result<u32> {
        if wide {
            self.u32()
        } else {
            Ok(u32::from(self.u16()?))
        }
    }
    fn name(&mut self) -> Result<[u8; 16]> {
        Ok(self.take(16)?.try_into().expect("16 bytes"))
    }
    fn string(&mut self, n: usize) -> Result<String> {
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| corrupt("text is not UTF-8"))
    }
    fn str16(&mut self) -> Result<String> {
        let n = self.u16()? as usize;
        self.string(n)
    }
    fn str32(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        self.string(n)
    }
    /// A count of items at least `min` bytes each, refused if the data
    /// can't hold them (so a corrupt count can't ask for a huge buffer).
    fn count(&mut self, min: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min) > self.0.len() {
            return Err(corrupt("a count larger than the data"));
        }
        Ok(n)
    }
}

/// Decodes `ryucad.mesh.1` or `ryucad.mesh.2`, checking every index.
pub fn decode(bytes: &[u8]) -> Result<Vec<WireBody>> {
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return Err(corrupt("not mesh data"));
    }
    let version = r.u32()?;
    if version != VERSION && version != COMPACT_VERSION {
        return Err(corrupt(&format!(
            "version {version}, expected {VERSION} or {COMPACT_VERSION}"
        )));
    }
    let compact = version == COMPACT_VERSION;
    let n = r.count(5)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let feature = r.str16()?;
        let hash = r.str16()?;
        let mesh = match r.u8()? {
            0 => Ok(decode_mesh(&mut r, compact)?),
            1 => Err(serde_json::from_str(&r.str32()?).map_err(|_| corrupt("bad error JSON"))?),
            _ => return Err(corrupt("bad status")),
        };
        out.push(WireBody {
            feature,
            hash,
            mesh,
        });
    }
    if !r.0.is_empty() {
        return Err(corrupt("trailing bytes"));
    }
    Ok(out)
}

fn decode_mesh(r: &mut Reader, compact: bool) -> Result<WireMesh> {
    let origin = [r.f64()?, r.f64()?, r.f64()?];
    let (chord, angle) = (r.f64()?, r.f64()?);
    let mut positions = Vec::new();
    for _ in 0..r.count(12)? {
        positions.push([r.f32()?, r.f32()?, r.f32()?]);
    }
    let np = positions.len() as u32;
    let wp = !compact || wide(positions.len());
    let ip = if wp { 4 } else { 2 };
    let mut corners = Vec::new();
    for _ in 0..r.count(ip + if compact { 4 } else { 12 })? {
        let p = r.index(wp)?;
        if p >= np {
            return Err(corrupt("a corner past the positions"));
        }
        let n = if compact {
            unoct([r.u16()? as i16, r.u16()? as i16])
        } else {
            [r.f32()?, r.f32()?, r.f32()?]
        };
        corners.push((p, n));
    }
    let nc = corners.len() as u32;
    let wc = !compact || wide(corners.len());
    let ic = if wc { 4 } else { 2 };
    let mut triangles = Vec::new();
    for _ in 0..r.count(3 * ic)? {
        let t = [r.index(wc)?, r.index(wc)?, r.index(wc)?];
        if t.iter().any(|i| *i >= nc) {
            return Err(corrupt("a triangle past the corners"));
        }
        triangles.push(t);
    }
    let nt = triangles.len() as u32;
    let mut faces = Vec::new();
    for _ in 0..r.count(32)? {
        let name = r.name()?;
        let (cs, ce, ts, te) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
        if cs > ce || ce > nc || ts > te || te > nt {
            return Err(corrupt("a face range past the data"));
        }
        faces.push(WireFace {
            name,
            corners: (cs, ce),
            triangles: (ts, te),
        });
    }
    let mut edges = Vec::new();
    for _ in 0..r.count(20)? {
        let name = r.name()?;
        let mut ps = Vec::new();
        for _ in 0..r.count(ip)? {
            let p = r.index(wp)?;
            if p >= np {
                return Err(corrupt("an edge point past the positions"));
            }
            ps.push(p);
        }
        edges.push((name, ps));
    }
    let mut vertices = Vec::new();
    for _ in 0..r.count(16 + ip)? {
        let name = r.name()?;
        let p = r.index(wp)?;
        if p >= np {
            return Err(corrupt("a vertex past the positions"));
        }
        vertices.push((name, p));
    }
    let mut faults = Vec::new();
    for _ in 0..r.count(18)? {
        faults.push((r.name()?, r.str16()?));
    }
    Ok(WireMesh {
        origin,
        chord,
        angle,
        positions,
        corners,
        triangles,
        faces,
        edges,
        vertices,
        faults,
    })
}

/// Encodes decoded bodies again: `ryucad.mesh.2` when `compact`, else
/// `ryucad.mesh.1`. What [`decode`] reads back is `bodies`, but for
/// compact normals, which come back within about 1e-4 rad. ryucad
/// encodes its kernel's meshes itself, through [`Writer`]; this is for
/// meshes made elsewhere (fixtures, tests, a cache written again).
pub fn encode(bodies: &[WireBody], compact: bool) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.0.extend_from_slice(MAGIC);
    w.u32(if compact { COMPACT_VERSION } else { VERSION });
    w.len(bodies.len());
    for b in bodies {
        w.str16(&b.feature);
        w.str16(&b.hash);
        let m = match &b.mesh {
            Ok(m) => m,
            Err(e) => {
                w.u8(1);
                w.str32(&e.to_string());
                continue;
            }
        };
        w.u8(0);
        m.origin.iter().for_each(|x| w.f64(*x));
        w.f64(m.chord);
        w.f64(m.angle);
        w.len(m.positions.len());
        m.positions.iter().flatten().for_each(|x| w.f32(*x));
        let (wp, wc) = (
            !compact || wide(m.positions.len()),
            !compact || wide(m.corners.len()),
        );
        w.len(m.corners.len());
        for (p, n) in &m.corners {
            w.index(*p, wp);
            if compact {
                oct(n.map(f64::from))
                    .into_iter()
                    .for_each(|x| w.u16(x as u16));
            } else {
                n.iter().for_each(|x| w.f32(*x));
            }
        }
        w.len(m.triangles.len());
        m.triangles.iter().flatten().for_each(|i| w.index(*i, wc));
        w.len(m.faces.len());
        for f in &m.faces {
            w.0.extend_from_slice(&f.name);
            [f.corners.0, f.corners.1, f.triangles.0, f.triangles.1]
                .into_iter()
                .for_each(|x| w.u32(x));
        }
        w.len(m.edges.len());
        for (name, ps) in &m.edges {
            w.0.extend_from_slice(name);
            w.len(ps.len());
            ps.iter().for_each(|p| w.index(*p, wp));
        }
        w.len(m.vertices.len());
        for (name, p) in &m.vertices {
            w.0.extend_from_slice(name);
            w.index(*p, wp);
        }
        w.len(m.faults.len());
        for (name, kind) in &m.faults {
            w.0.extend_from_slice(name);
            w.str16(kind);
        }
    }
    w.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two bodies: a triangle with a face, an edge, a vertex and a
    /// fault, and one whose mesh failed.
    fn bodies() -> Vec<WireBody> {
        let name = |b: u8| [b; 16];
        vec![
            WireBody {
                feature: "f1".into(),
                hash: "h1".into(),
                mesh: Ok(WireMesh {
                    origin: [1.0, -2.0, 0.5],
                    chord: 1e-5,
                    angle: 0.25,
                    positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                    corners: vec![
                        (0, [0.0, 0.0, 1.0]),
                        (1, [0.0, 0.0, 1.0]),
                        (2, [0.0, 0.0, 1.0]),
                    ],
                    triangles: vec![[0, 1, 2]],
                    faces: vec![WireFace {
                        name: name(1),
                        corners: (0, 3),
                        triangles: (0, 1),
                    }],
                    edges: vec![(name(2), vec![0, 1])],
                    vertices: vec![(name(3), 2)],
                    faults: vec![(name(1), "Sliver".into())],
                }),
            },
            WireBody {
                feature: "f2".into(),
                hash: String::new(),
                mesh: Err(serde_json::json!({"code": "rebuild_failed"})),
            },
        ]
    }

    #[test]
    fn decoded_bodies_encode_back_to_themselves_at_both_versions() {
        for compact in [false, true] {
            let bytes = encode(&bodies(), compact);
            assert_eq!(decode(&bytes).unwrap(), bodies(), "compact {compact}");
            assert_eq!(encode(&decode(&bytes).unwrap(), compact), bytes);
        }
    }

    #[test]
    fn every_truncation_and_a_bad_index_are_refused() {
        for compact in [false, true] {
            let bytes = encode(&bodies(), compact);
            for n in 0..bytes.len() {
                assert!(decode(&bytes[..n]).is_err(), "{n}");
            }
        }
        let mut b = bodies();
        if let Ok(m) = &mut b[0].mesh {
            m.triangles[0][2] = 3;
        }
        let e = decode(&encode(&b, false)).unwrap_err();
        assert_eq!(e.why, "a triangle past the corners");
        assert!(e.to_string().starts_with("bad ryucad.mesh.1 data"));
    }

    #[test]
    fn a_unit_normal_survives_its_octahedral_form() {
        for n in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.6, -0.8, 0.0]] {
            let m = unoct(oct(n));
            let d: f64 = (0..3).map(|k| (f64::from(m[k]) - n[k]).abs()).sum();
            assert!(d < 1e-3, "{n:?} -> {m:?}");
        }
    }
}
