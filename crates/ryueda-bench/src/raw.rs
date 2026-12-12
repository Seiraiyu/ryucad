//! ngspice's raw files (`ngspice -b -r FILE`): one plot per analysis,
//! each a header (`Plotname:`, `Flags:`, `No. Variables:`, `No. Points:`,
//! `Variables:` with a line a vector) and its values, as text
//! (`Values:`, a point's index then one number a vector, `re,im` when
//! complex) or binary (`Binary:`, each point's vectors as little-endian
//! `f64`s, two a value when complex). Binary keeps every bit, so it is
//! what the comparison reads; text is read too, for a raw file written
//! with `SPICE_ASCIIRAWFILE=1`.
//!
//! Vector names are put in `ryu-spice`'s form: lower case, a node as
//! `v(<node>)` and a branch (`v1#branch`) as `i(<element>)`.

/// One analysis's answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Plot {
    /// `Plotname:` (`Transient Analysis`, `AC Analysis`, `Operating
    /// Point`, `DC transfer characteristic`).
    pub name: String,
    pub complex: bool,
    /// Each vector's name, in `ryu-spice`'s form, and type (`time`,
    /// `frequency`, `voltage`, `current`), in the file's order: the
    /// first is the scale, except at an operating point.
    pub vectors: Vec<(String, String)>,
    /// Each vector's values, as `[re, im]` (`im` 0 when real).
    pub values: Vec<Vec<[f64; 2]>>,
}

impl Plot {
    fn index(&self, name: &str) -> Option<usize> {
        self.vectors
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(name))
    }

    /// A vector's real parts, by name in `ryu-spice`'s form.
    pub fn real(&self, name: &str) -> Option<Vec<f64>> {
        let i = self.index(name)?;
        Some(self.values[i].iter().map(|v| v[0]).collect())
    }

    /// A vector's values as `[re, im]`, by name.
    pub fn complex(&self, name: &str) -> Option<&[[f64; 2]]> {
        self.index(name).map(|i| self.values[i].as_slice())
    }

    /// The scale's values (time, frequency, the swept source): the
    /// first vector's real parts.
    pub fn scale(&self) -> Vec<f64> {
        self.values
            .first()
            .map(|v| v.iter().map(|x| x[0]).collect())
            .unwrap_or_default()
    }
}

/// A vector's name in `ryu-spice`'s form: lower case, `v1#branch` as
/// `i(v1)`, a bare node of type `voltage` as `v(<node>)`.
pub fn normalise(name: &str, kind: &str) -> String {
    let n = name.to_ascii_lowercase();
    if let Some(e) = n.strip_suffix("#branch") {
        return format!("i({e})");
    }
    if kind == "voltage" && !n.starts_with("v(") {
        return format!("v({n})");
    }
    n
}

/// Each vector's values, as `[re, im]`.
type Columns = Vec<Vec<[f64; 2]>>;

/// Every plot of a raw file, in order.
pub fn read(bytes: &[u8]) -> Result<Vec<Plot>, String> {
    let mut at = 0;
    let mut plots = Vec::new();
    while at < bytes.len() {
        if bytes[at..].iter().all(u8::is_ascii_whitespace) {
            break;
        }
        let (plot, next) = one(bytes, at)?;
        plots.push(plot);
        at = next;
    }
    Ok(plots)
}

/// The line starting at `at` (without its end) and where the next starts.
fn line(bytes: &[u8], at: usize) -> (&str, usize) {
    let end = bytes[at..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |p| at + p);
    let text = std::str::from_utf8(&bytes[at..end]).unwrap_or("");
    (text.trim_end_matches('\r'), (end + 1).min(bytes.len()))
}

/// One plot from `at`, and where the next starts.
fn one(bytes: &[u8], mut at: usize) -> Result<(Plot, usize), String> {
    let mut name = String::new();
    let mut complex = false;
    let mut nvars = None;
    let mut npoints = None;
    let mut vectors = Vec::new();
    loop {
        if at >= bytes.len() {
            return Err(format!("a plot ends in its header: {name:?}"));
        }
        let (text, next) = line(bytes, at);
        at = next;
        let (key, rest) = text.split_once(':').unwrap_or((text, ""));
        let rest = rest.trim();
        match key.trim() {
            "Plotname" => name = rest.to_owned(),
            "Flags" => complex = rest.split_whitespace().any(|f| f == "complex"),
            "No. Variables" => nvars = Some(number(rest, "No. Variables")?),
            "No. Points" => npoints = Some(number(rest, "No. Points")?),
            "Variables" => {
                let n = nvars.ok_or("Variables before No. Variables")?;
                // ngspice writes the first vector on the `Variables:` line
                // itself only when there is something after the colon.
                let mut first = (!rest.is_empty()).then(|| rest.to_owned());
                for _ in 0..n {
                    let entry = match first.take() {
                        Some(e) => e,
                        None => {
                            let (t, next) = line(bytes, at);
                            at = next;
                            t.to_owned()
                        }
                    };
                    let mut f = entry.split_whitespace();
                    let (_, Some(v), Some(k)) = (f.next(), f.next(), f.next()) else {
                        return Err(format!("a vector's line reads {entry:?}"));
                    };
                    vectors.push((normalise(v, k), k.to_ascii_lowercase()));
                }
            }
            "Values" | "Binary" => {
                let n = nvars.ok_or("values before No. Variables")?;
                let points = npoints.ok_or("values before No. Points")?;
                if vectors.len() != n {
                    return Err(format!("{} vectors listed of {n}", vectors.len()));
                }
                let (values, next) = if key.trim() == "Binary" {
                    binary(bytes, at, n, points, complex)?
                } else {
                    text_values(bytes, at, n, points, complex)?
                };
                let plot = Plot {
                    name,
                    complex,
                    vectors,
                    values,
                };
                return Ok((plot, next));
            }
            _ => {}
        }
    }
}

fn number(text: &str, what: &str) -> Result<usize, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{what} reads {text:?}"))
}

fn float(text: &str) -> Result<f64, String> {
    text.parse().map_err(|_| format!("a value reads {text:?}"))
}

/// `points` points of `n` vectors written as text from `at`.
fn text_values(
    bytes: &[u8],
    mut at: usize,
    n: usize,
    points: usize,
    complex: bool,
) -> Result<(Columns, usize), String> {
    let mut values = vec![Vec::with_capacity(points); n];
    let token = |at: &mut usize| -> Result<String, String> {
        while *at < bytes.len() && bytes[*at].is_ascii_whitespace() {
            *at += 1;
        }
        let start = *at;
        while *at < bytes.len() && !bytes[*at].is_ascii_whitespace() {
            *at += 1;
        }
        if start == *at {
            return Err("the values end early".into());
        }
        Ok(String::from_utf8_lossy(&bytes[start..*at]).into_owned())
    };
    for _ in 0..points {
        token(&mut at)?;
        for v in values.iter_mut() {
            let t = token(&mut at)?;
            let value = if complex {
                let (re, im) = t
                    .split_once(',')
                    .ok_or_else(|| format!("a complex value reads {t:?}"))?;
                [float(re)?, float(im)?]
            } else {
                [float(&t)?, 0.0]
            };
            v.push(value);
        }
    }
    // The rest of the last line.
    let (_, next) = line(bytes, at);
    Ok((values, next))
}

/// `points` points of `n` vectors as little-endian `f64`s from `at`.
fn binary(
    bytes: &[u8],
    at: usize,
    n: usize,
    points: usize,
    complex: bool,
) -> Result<(Columns, usize), String> {
    let width = if complex { 16 } else { 8 };
    let end = at + points * n * width;
    if end > bytes.len() {
        return Err(format!(
            "{points} points of {n} vectors need {} bytes, {} are left",
            end - at,
            bytes.len() - at
        ));
    }
    let f = |i: usize| f64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
    let mut values = vec![Vec::with_capacity(points); n];
    let mut i = at;
    for _ in 0..points {
        for v in values.iter_mut() {
            v.push(if complex {
                [f(i), f(i + 8)]
            } else {
                [f(i), 0.0]
            });
            i += width;
        }
    }
    // A plot after it starts on a line of its own.
    let next = if bytes.get(end) == Some(&b'\n') {
        end + 1
    } else {
        end
    };
    Ok((values, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transient and an AC sweep as ngspice writes them as text, one
    /// after the other.
    const TEXT: &str = "Title: rc\n\
Date: Thu Dec 10 12:00:00  2026\n\
Plotname: Transient Analysis\n\
Flags: real\n\
No. Variables: 3\n\
No. Points: 2               \n\
Variables:\n\
\t0\ttime\ttime\n\
\t1\tv(out)\tvoltage\n\
\t2\tv1#branch\tcurrent\n\
Values:\n\
 0\t0.000000000000000e+00\n\
\t0.000000000000000e+00\n\
\t-1.000000000000000e-03\n\
\n\
 1\t1.000000000000000e-06\n\
\t6.321205588285577e-01\n\
\t-3.678794411714423e-04\n\
\n\
Title: rc\n\
Date: Thu Dec 10 12:00:00  2026\n\
Plotname: AC Analysis\n\
Flags: complex\n\
No. Variables: 2\n\
No. Points: 1\n\
Variables:\n\
\t0\tfrequency\tfrequency\tgrid=3\n\
\t1\tout\tvoltage\n\
Values:\n\
 0\t1.000000000000000e+03,0.000000000000000e+00\n\
\t5.000000000000000e-01,-5.000000000000000e-01\n\
\n";

    #[test]
    fn text_plots_are_read_one_after_another() {
        let plots = read(TEXT.as_bytes()).unwrap();
        assert_eq!(plots.len(), 2);
        let tran = &plots[0];
        assert_eq!(tran.name, "Transient Analysis");
        assert!(!tran.complex);
        assert_eq!(tran.scale(), [0.0, 1e-6]);
        assert_eq!(tran.real("v(out)").unwrap(), [0.0, 0.6321205588285577]);
        assert_eq!(tran.real("i(v1)").unwrap(), [-1e-3, -3.678794411714423e-4]);
        let ac = &plots[1];
        assert!(ac.complex);
        assert_eq!(ac.vectors[1].0, "v(out)", "a bare node is v(node)");
        assert_eq!(ac.complex("v(out)").unwrap(), [[0.5, -0.5]]);
        assert_eq!(ac.scale(), [1e3]);
    }

    /// The same numbers in binary, each bit kept.
    #[test]
    fn binary_plots_keep_every_bit() {
        let mut bytes = b"Title: rc\nPlotname: Transient Analysis\nFlags: real\n\
No. Variables: 2\nNo. Points: 2\nVariables:\n\t0\ttime\ttime\n\t1\tv(out)\tvoltage\nBinary:\n"
            .to_vec();
        let third = 1.0 / 3.0;
        for v in [0.0, 0.1, 1e-6, third] {
            bytes.extend_from_slice(&f64::to_le_bytes(v));
        }
        bytes.extend_from_slice(
            b"Title: op\nPlotname: Operating Point\nFlags: complex\nNo. Variables: 1\n\
No. Points: 1\nVariables:\n\t0\tv(a)\tvoltage\nBinary:\n",
        );
        for v in [2.5, -1.0] {
            bytes.extend_from_slice(&f64::to_le_bytes(v));
        }
        let plots = read(&bytes).unwrap();
        assert_eq!(plots.len(), 2);
        assert_eq!(plots[0].real("v(out)").unwrap(), [0.1, third]);
        assert_eq!(plots[0].scale(), [0.0, 1e-6]);
        assert_eq!(plots[1].complex("V(A)").unwrap(), [[2.5, -1.0]]);
    }

    #[test]
    fn a_short_file_is_refused_not_misread() {
        let bytes = b"Plotname: x\nFlags: real\nNo. Variables: 1\nNo. Points: 3\n\
Variables:\n\t0\ttime\ttime\nBinary:\n\0\0\0\0\0\0\0\0";
        assert!(read(bytes).unwrap_err().contains("3 points of 1 vectors"));
        assert!(read(b"Plotname: x\nFlags: real\n").is_err());
    }

    #[test]
    fn names_take_ryu_spices_form() {
        assert_eq!(normalise("V1#branch", "current"), "i(v1)");
        assert_eq!(normalise("x1.mid", "voltage"), "v(x1.mid)");
        assert_eq!(normalise("V(OUT)", "voltage"), "v(out)");
        assert_eq!(normalise("time", "time"), "time");
    }
}
