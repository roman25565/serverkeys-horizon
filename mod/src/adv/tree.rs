//! The tree the server sent, and where each advancement stands on its tab. Pure logic: no host.

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Task,
    Goal,
    Challenge,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub parent: Option<String>,
    pub frame: Frame,
    pub icon: String,
    pub hidden: bool,
    pub title_json: String,
    pub desc_json: String,
    /// A tab's background texture (`minecraft:block/stone`); a root only.
    pub background: Option<String>,
}

/// One `A` line of the wire (see `server`).
pub fn parse_line(line: &str) -> Option<Entry> {
    let f: Vec<&str> = line.split('\t').collect();
    if f.len() < 8 || f[0] != "A" || f[1].is_empty() {
        return None;
    }
    Some(Entry {
        id: f[1].to_owned(),
        parent: (f[2] != "-" && !f[2].is_empty()).then(|| f[2].to_owned()),
        frame: match f[3] {
            "g" => Frame::Goal,
            "c" => Frame::Challenge,
            _ => Frame::Task,
        },
        icon: f[4].to_owned(),
        hidden: f[5] == "1",
        title_json: f[6].to_owned(),
        desc_json: f[7].to_owned(),
        background: f.get(8).filter(|b| !b.is_empty() && **b != "-").map(|b| (*b).to_owned()),
    })
}

/// A message's header: (generation, part, parts).
pub fn parse_header(line: &str) -> Option<(u32, usize, usize)> {
    let f: Vec<&str> = line.split('\t').collect();
    if f.len() != 4 || f[0] != "H" {
        return None;
    }
    let (g, i, n) = (f[1].parse().ok()?, f[2].parse().ok()?, f[3].parse().ok()?);
    (n > 0 && n <= 64 && i < n).then_some((g, i, n))
}

/// Where the shown advancements of one tab stand: `pos[i]` for entry `i` (depth, row), in the
/// order of the entries; roots of other tabs and unshown entries are absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub pos: HashMap<usize, (f32, f32)>,
    /// Parent-child pairs to join with a line.
    pub links: Vec<(usize, usize)>,
    /// Bounds: min depth, min row, max depth, max row.
    pub bounds: [f32; 4],
}

/// The children of every entry among `shown`, in entry order.
pub fn children(entries: &[Entry], shown: &[bool]) -> Vec<Vec<usize>> {
    let index: HashMap<&str, usize> = entries.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let mut kids = vec![Vec::new(); entries.len()];
    for (i, e) in entries.iter().enumerate() {
        if !shown[i] {
            continue;
        }
        if let Some(p) = e.parent.as_deref().and_then(|p| index.get(p)) {
            if shown[*p] && *p != i {
                kids[*p].push(i);
            }
        }
    }
    kids
}

/// The root of each entry (following parents; None when the chain breaks, loops or passes an
/// unshown entry).
pub fn roots(entries: &[Entry], shown: &[bool]) -> Vec<Option<usize>> {
    let index: HashMap<&str, usize> = entries.iter().enumerate().map(|(i, e)| (e.id.as_str(), i)).collect();
    let mut out = vec![None; entries.len()];
    for start in 0..entries.len() {
        let mut at = start;
        let mut steps = 0;
        out[start] = loop {
            if !shown[at] || steps > 256 {
                break None;
            }
            match entries[at].parent.as_deref() {
                None => break Some(at),
                Some(p) => match index.get(p) {
                    Some(&q) => at = q,
                    None => break None,
                },
            }
            steps += 1;
        };
    }
    out
}

/// Lays out the subtree of `root`: children to the right, one column per step, siblings below one
/// another; a subtree moves up next to its neighbours as far as no depth of the two overlaps
/// (so a short branch tucks in beside a deep one), and a parent sits in the middle of its
/// children.
pub fn layout(root: usize, kids: &[Vec<usize>]) -> Layout {
    // Each subtree: its nodes as (index, depth from it, row from it) and its contour per depth.
    struct Sub {
        nodes: Vec<(usize, u32, f32)>,
        contour: Vec<(f32, f32)>,
    }
    fn go(n: usize, kids: &[Vec<usize>], depth: u32) -> Sub {
        if depth > 200 || kids[n].is_empty() {
            return Sub { nodes: vec![(n, 0, 0.0)], contour: vec![(0.0, 0.0)] };
        }
        let mut nodes = Vec::new();
        let mut contour: Vec<(f32, f32)> = Vec::new();
        let mut first = 0.0;
        let mut last = 0.0;
        for (k, &c) in kids[n].iter().enumerate() {
            let sub = go(c, kids, depth + 1);
            let shift = if k == 0 {
                0.0
            } else {
                let mut s: f32 = last + 1.0;
                for (d, &(lo, _)) in sub.contour.iter().enumerate() {
                    if let Some(&(_, hi)) = contour.get(d) {
                        s = s.max(hi - lo + 1.0);
                    }
                }
                s
            };
            if k == 0 {
                first = shift;
            }
            last = shift;
            for (d, &(lo, hi)) in sub.contour.iter().enumerate() {
                let (lo, hi) = (lo + shift, hi + shift);
                if let Some(c) = contour.get_mut(d) {
                    c.0 = c.0.min(lo);
                    c.1 = c.1.max(hi);
                } else {
                    contour.push((lo, hi));
                }
            }
            nodes.extend(sub.nodes.into_iter().map(|(i, d, r)| (i, d + 1, r + shift)));
        }
        let mid = ((first + last) / 2.0).round();
        let mut out = vec![(n, 0, 0.0)];
        out.extend(nodes.into_iter().map(|(i, d, r)| (i, d, r - mid)));
        let mut full = vec![(0.0, 0.0)];
        full.extend(contour.into_iter().map(|(lo, hi)| (lo - mid, hi - mid)));
        Sub { nodes: out, contour: full }
    }
    let sub = go(root, kids, 0);
    let mut l = Layout::default();
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (i, d, r) in sub.nodes {
        let p = (d as f32, r);
        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
        l.pos.insert(i, p);
        for &c in &kids[i] {
            l.links.push((i, c));
        }
    }
    l.bounds = b;
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: &str, parent: Option<&str>) -> Entry {
        Entry {
            id: id.into(),
            parent: parent.map(Into::into),
            frame: Frame::Task,
            icon: "minecraft:stone".into(),
            hidden: false,
            title_json: "\"x\"".into(),
            desc_json: "\"y\"".into(),
            background: None,
        }
    }

    #[test]
    fn no_two_nodes_share_a_place() {
        let mut v = vec![e("r", None)];
        for i in 0..6 {
            v.push(e(&format!("a{i}"), Some("r")));
            for j in 0..i {
                v.push(e(&format!("a{i}b{j}"), Some(&format!("a{i}"))));
                if j % 2 == 0 {
                    v.push(e(&format!("a{i}b{j}c"), Some(&format!("a{i}b{j}"))));
                }
            }
        }
        let shown = vec![true; v.len()];
        let kids = children(&v, &shown);
        let l = layout(0, &kids);
        assert_eq!(l.pos.len(), v.len());
        let mut seen = std::collections::HashSet::new();
        for p in l.pos.values() {
            assert!(seen.insert(((p.0 * 10.0) as i32, (p.1 * 10.0) as i32)), "overlap at {p:?}");
        }
        assert_eq!(l.links.len(), v.len() - 1);
    }

    #[test]
    fn wire_lines() {
        let a = parse_line("A\tminecraft:story/root\t-\tg\tminecraft:grass_block\t0\t{\"text\":\"a\"}\t{\"text\":\"b\"}\tminecraft:block/stone").unwrap();
        assert_eq!(a.background.as_deref(), Some("minecraft:block/stone"));
        assert_eq!(a.parent, None);
        assert_eq!(a.frame, Frame::Goal);
        assert_eq!(parse_header("H\t3\t0\t2"), Some((3, 0, 2)));
        assert_eq!(parse_header("H\t3\t2\t2"), None);
    }

    #[test]
    fn broken_chains_have_no_root() {
        let v = vec![e("r", None), e("a", Some("r")), e("b", Some("gone")), e("c", Some("a"))];
        let shown = vec![true, false, true, true];
        assert_eq!(roots(&v, &shown), vec![Some(0), None, None, None]);
    }
}
