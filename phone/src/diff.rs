//! A unified diff split into files and lines, for one-column reading on a phone.

#[derive(Clone, Debug, Default)]
pub struct File {
    pub path: String,
    pub add: u32,
    pub del: u32,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug)]
pub struct Line {
    /// '+', '-', ' ', or '@' for a hunk header.
    pub kind: char,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

pub fn parse(patch: &str) -> Vec<File> {
    let mut files: Vec<File> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    for l in patch.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            let path = rest.split(" b/").nth(1).unwrap_or(rest).to_string();
            files.push(File { path, ..File::default() });
            continue;
        }
        let Some(f) = files.last_mut() else { continue };
        if let Some(p) = l.strip_prefix("+++ b/") {
            f.path = p.to_string();
        } else if l.starts_with("+++ ") || l.starts_with("--- ") || l.starts_with("index ") || l.starts_with("new file") || l.starts_with("deleted file") || l.starts_with("similarity") || l.starts_with("rename ") {
        } else if let Some(h) = l.strip_prefix("@@ ") {
            // @@ -12,7 +12,9 @@ context
            let mut nums = h.split_whitespace();
            old = nums.next().and_then(|o| o.trim_start_matches('-').split(',').next()?.parse().ok()).unwrap_or(1);
            new = nums.next().and_then(|n| n.trim_start_matches('+').split(',').next()?.parse().ok()).unwrap_or(1);
            let ctx = h.split_once("@@").map_or("", |x| x.1).trim().to_string();
            f.lines.push(Line { kind: '@', old: None, new: None, text: ctx });
        } else if let Some(t) = l.strip_prefix('+') {
            f.add += 1;
            f.lines.push(Line { kind: '+', old: None, new: Some(new), text: t.to_string() });
            new += 1;
        } else if let Some(t) = l.strip_prefix('-') {
            f.del += 1;
            f.lines.push(Line { kind: '-', old: Some(old), new: None, text: t.to_string() });
            old += 1;
        } else if !l.starts_with('\\') {
            let t = l.strip_prefix(' ').unwrap_or(l);
            f.lines.push(Line { kind: ' ', old: Some(old), new: Some(new), text: t.to_string() });
            old += 1;
            new += 1;
        }
    }
    files
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_follow_the_hunk_header() {
        let f = &super::parse("diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -10,3 +20,4 @@ fn main\n keep\n-gone\n+new\n+also\n keep2\n")[0];
        assert_eq!((f.path.as_str(), f.add, f.del), ("x.rs", 2, 1));
        let nums: Vec<_> = f.lines.iter().map(|l| (l.kind, l.old, l.new)).collect();
        assert_eq!(nums[1], (' ', Some(10), Some(20)));
        assert_eq!(nums[2], ('-', Some(11), None));
        assert_eq!(nums[4], ('+', None, Some(22)));
        assert_eq!(nums[5], (' ', Some(12), Some(23)));
    }
}
