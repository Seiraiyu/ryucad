//! Numbers as IPC-2581 writes them.

use ryu_board::geom::Nm;

pub fn mm(v: Nm) -> String {
    v.to_string()
}
