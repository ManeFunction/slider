//! The real size of OSD text, which only mpv knows.

use std::ffi::{CStr, CString, c_char};

use libmpv2::{Mpv, mpv_format};
use libmpv2_sys::{
    mpv_command_node, mpv_free_node_contents, mpv_node, mpv_node__bindgen_ty_1, mpv_node_list,
};

/// The left edge of what `ass` draws on a `w` × `h` screen, without drawing it.
/// The right edge mpv gives is no use: the last letter comes with a few pixels
/// of padding. `None` when nothing shows, or before mpv has a screen.
pub fn left_edge(mpv: &Mpv, ass: &str, (w, h): (f64, f64)) -> Option<f64> {
    let ass = CString::new(ass).ok()?;
    let string = |s: &CStr| mpv_node {
        u: mpv_node__bindgen_ty_1 {
            string: s.as_ptr().cast_mut(),
        },
        format: mpv_format::String,
    };
    let int = |n: i64| mpv_node {
        u: mpv_node__bindgen_ty_1 { int64: n },
        format: mpv_format::Int64,
    };
    let flag = || mpv_node {
        u: mpv_node__bindgen_ty_1 { flag: 1 },
        format: mpv_format::Flag,
    };
    let (keys, mut values): (Vec<&CStr>, Vec<mpv_node>) = [
        (c"name", string(c"osd-overlay")),
        // Hidden, under an id that no overlay on screen has.
        (c"id", int(63)),
        (c"format", string(c"ass-events")),
        (c"data", string(&ass)),
        (c"res_x", int(w as i64)),
        (c"res_y", int(h as i64)),
        (c"hidden", flag()),
        (c"compute_bounds", flag()),
    ]
    .into_iter()
    .unzip();
    let mut keys: Vec<*mut c_char> = keys.iter().map(|k| k.as_ptr().cast_mut()).collect();
    let mut list = mpv_node_list {
        num: values.len() as i32,
        values: values.as_mut_ptr(),
        keys: keys.as_mut_ptr(),
    };
    let mut args = mpv_node {
        u: mpv_node__bindgen_ty_1 { list: &mut list },
        format: mpv_format::Map,
    };
    let mut result = mpv_node {
        u: mpv_node__bindgen_ty_1 { int64: 0 },
        format: mpv_format::None,
    };
    // SAFETY: mpv only reads `args`, and everything it points to outlives the
    // call. mpv fills `result`, which is read by its format and then freed.
    unsafe {
        if mpv_command_node(mpv.ctx.as_ptr(), &mut args, &mut result) < 0 {
            return None;
        }
        let (x0, x1) = (number(&result, c"x0"), number(&result, c"x1"));
        mpv_free_node_contents(&mut result);
        x0.filter(|x0| x1.is_some_and(|x1| x1 > *x0))
    }
}

/// The number under `key` in a map.
///
/// # Safety
/// `node` must be a valid node from mpv.
unsafe fn number(node: &mpv_node, key: &CStr) -> Option<f64> {
    if node.format != mpv_format::Map {
        return None;
    }
    unsafe {
        let list = &*node.u.list;
        let at = (0..list.num as usize).find(|&i| CStr::from_ptr(*list.keys.add(i)) == key)?;
        let value = &*list.values.add(at);
        match value.format {
            mpv_format::Int64 => Some(value.u.int64 as f64),
            mpv_format::Double => Some(value.u.double_),
            _ => None,
        }
    }
}
