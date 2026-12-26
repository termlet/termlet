//! 文件列表的显示与选择规则（远程栏与本地栏共用）。
//!
//! - 排序（[`sort_entries`]）：按名称、大小、修改时间或权限，升序或降序；文件夹始终在文件前面。名称按自然顺序
//!   （不区分大小写，数字按数值：a、z、B2、b10）；取值相同的按名称升序，没有取值的放在最后。点表头后的方向见
//!   [`sort_toggled`]。
//! - 选择：单击只选这一项并作为锚点；Ctrl 单击增减这一项；Shift 单击从锚点到这里连续选择。
//! - 键盘：当前行（可以停在“..”上，它不能选中）随方向键移动，规则见 [`Selection::move_to`]；按名字跳转见
//!   [`type_ahead`]。
//! - 筛选当前目录见 [`NameFilter`]；筛不到时“在终端中查找”的命令见 [`find_command`]。
//! - 名称中看不见的控制字符与双向控制字符写成 `<U+XXXX>`（防止 RLO 伪装扩展名），只用于显示。

use std::cmp::Ordering;
use std::collections::BTreeSet;

use termlet_core::ui_state::{SftpSort, SftpSortColumn};

/// 比较两个名称：不区分大小写，连续的数字按数值比较。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (da, db) = (take(&mut a), take(&mut b));
                let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                let order = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// 排序时比较的一项（[`sort_entries`] 从列表的项中取出）。
#[derive(Clone, Copy, Debug)]
pub struct SortFields<'a> {
    /// 目录，或指向目录的符号链接
    pub is_dir: bool,
    pub name: &'a str,
    /// 字节数（文件夹的不显示，不参与排序）
    pub size: u64,
    /// 修改时间；不知道时为 `None`
    pub modified: Option<i64>,
    /// 权限的写法（`drwxr-xr-x`）；没有时为 `None`
    pub mode: Option<&'a str>,
}

/// 按 `sort` 排序：
///
/// - 文件夹始终在文件前面（升序、降序都是）；“..”不在其中，由列表放在最上面。
/// - 名称按 [`natural_cmp`]。按大小排时文件夹没有大小，彼此按名称。
/// - 修改时间、权限没有取值的放在最后（升序、降序都是）。
/// - 权限按显示的写法逐个字符比较（类型字符在前；同一类型中 `-` 小于字母，权限少的在前）：简单、稳定，与看到的一致。
/// - 取值相同时按名称升序；名称只差大小写等时再按名称的原始写法，排出的顺序与原来的先后无关。
pub fn sort_entries<T>(entries: &mut [T], sort: SftpSort, fields: impl Fn(&T) -> SortFields<'_>) {
    entries.sort_by(|x, y| compare_entries(&fields(x), &fields(y), sort));
}

fn compare_entries(a: &SortFields<'_>, b: &SortFields<'_>, sort: SftpSort) -> Ordering {
    let directed = |order: Ordering| {
        if sort.descending {
            order.reverse()
        } else {
            order
        }
    };
    let by_name = || natural_cmp(a.name, b.name).then_with(|| a.name.cmp(b.name));
    // 走到这里时两项都是文件夹或都是文件
    let by_column = || match sort.column {
        SftpSortColumn::Name => directed(by_name()),
        SftpSortColumn::Size if a.is_dir => by_name(),
        SftpSortColumn::Size => directed(a.size.cmp(&b.size)).then_with(by_name),
        SftpSortColumn::Modified => {
            missing_last(a.modified, b.modified, directed).then_with(by_name)
        }
        SftpSortColumn::Mode => missing_last(a.mode, b.mode, directed).then_with(by_name),
    };
    b.is_dir.cmp(&a.is_dir).then_with(by_column)
}

/// 都有取值时按方向比较；没有取值的在后面，不看方向。
fn missing_last<V: Ord>(
    a: Option<V>,
    b: Option<V>,
    directed: impl Fn(Ordering) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => directed(a.cmp(&b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// 点了 `column` 的表头后的排序：同一列切换升降；换到别的列时名称、权限从升序开始，大小、修改时间从降序开始
/// （最大、最新的在上）。
pub fn sort_toggled(sort: SftpSort, column: SftpSortColumn) -> SftpSort {
    let descending = if sort.column == column {
        !sort.descending
    } else {
        matches!(column, SftpSortColumn::Size | SftpSortColumn::Modified)
    };
    SftpSort { column, descending }
}

/// 名称中看不见的控制字符与双向控制字符写成 `<U+XXXX>`；远程文件名中解码不了的字节（按主机设置的文件名编码，
/// 见 [`termlet_core::sftp::raw_byte`]）写成 `<0xNN>`。
pub fn visible_name(name: &str) -> String {
    let hidden = |c: char| {
        matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{61c}' | '\u{200e}' | '\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let raw = termlet_core::sftp::raw_byte;
    if !name.chars().any(|c| hidden(c) || raw(c).is_some()) {
        return name.to_string();
    }
    name.chars()
        .map(|c| match raw(c) {
            Some(b) => format!("<0x{b:02X}>"),
            None if hidden(c) => format!("<U+{:04X}>", c as u32),
            None => c.to_string(),
        })
        .collect()
}

/// 文件大小：1024 进制，不足 1 KB 写整数 B，其余保留一位小数。
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < UNITS.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// 列表中的选择：选中的名称、Shift 连续选择的起点与键盘操作的当前行。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub selected: BTreeSet<String>,
    pub anchor: Option<String>,
    /// 当前行（单击、键盘移动到的项；可以是“..”，它不在选择中）
    pub cursor: Option<String>,
}

/// 键盘移动当前行时怎样改选择。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyMove {
    /// 只选中到达的项（方向键、Home / End、PageUp / PageDown）
    Select,
    /// 从锚点连续选择到到达的项（加 Shift）
    Extend,
    /// 只移动当前行，选择不变（加 Ctrl）
    Cursor,
}

/// 单击时的修饰键。
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickMods {
    pub shift: bool,
    /// Ctrl（macOS 上为 Cmd）
    pub toggle: bool,
}

impl Selection {
    /// 单击 `name` 后的选择；`names` 为列表中按显示顺序排列的全部名称。
    pub fn click(&mut self, names: &[&str], name: &str, mods: ClickMods) {
        if mods.shift
            && let Some(anchor) = &self.anchor
            && let (Some(i), Some(j)) = (
                names.iter().position(|n| n == anchor),
                names.iter().position(|n| *n == name),
            )
        {
            let (from, to) = (i.min(j), i.max(j));
            self.selected = names[from..=to].iter().map(|n| n.to_string()).collect();
            self.cursor = Some(name.to_string());
            return;
        }
        if mods.toggle {
            if !self.selected.remove(name) {
                self.selected.insert(name.to_string());
            }
        } else {
            self.selected = [name.to_string()].into();
        }
        self.anchor = Some(name.to_string());
        self.cursor = Some(name.to_string());
    }

    /// 只选中这一项（右键、拖动没有选中的项时）。
    pub fn only(&mut self, name: &str) {
        self.selected = [name.to_string()].into();
        self.anchor = Some(name.to_string());
        self.cursor = Some(name.to_string());
    }

    /// 键盘把当前行移到 `to`；`names` 为可以选中的名称（按显示顺序，不含“..”）。
    ///
    /// `to` 不能选中时（“..”）：只选中的移动清空选择，连续选择到第一项为止。连续选择以锚点为起点，没有锚点时
    /// 以原来的当前行为起点（资源管理器的做法）。
    pub fn move_to(&mut self, names: &[&str], to: &str, how: KeyMove) {
        let selectable = names.contains(&to);
        match how {
            KeyMove::Select if selectable => {
                self.selected = [to.to_string()].into();
                self.anchor = Some(to.to_string());
            }
            KeyMove::Select => {
                self.selected.clear();
                self.anchor = None;
            }
            KeyMove::Extend => {
                let end = if selectable {
                    Some(to)
                } else {
                    names.first().copied()
                };
                if let Some(end) = end {
                    let known =
                        |n: &Option<String>| n.clone().filter(|n| names.contains(&n.as_str()));
                    let anchor = known(&self.anchor)
                        .or_else(|| known(&self.cursor))
                        .unwrap_or_else(|| end.to_string());
                    let i = names.iter().position(|n| *n == anchor).unwrap_or(0);
                    let j = names.iter().position(|n| *n == end).unwrap_or(0);
                    let (from, to) = (i.min(j), i.max(j));
                    self.selected = names[from..=to].iter().map(|n| n.to_string()).collect();
                    self.anchor = Some(anchor);
                }
            }
            KeyMove::Cursor => {}
        }
        self.cursor = Some(to.to_string());
    }

    /// 增减当前行（Ctrl+空格）；当前行是“..”或没有当前行时不变。
    pub fn toggle_cursor(&mut self, names: &[&str]) {
        let Some(cursor) = self.cursor.clone() else {
            return;
        };
        if names.contains(&cursor.as_str()) {
            if !self.selected.remove(&cursor) {
                self.selected.insert(cursor.clone());
            }
            self.anchor = Some(cursor);
        }
    }

    pub fn all(&mut self, names: &[&str]) {
        self.selected = names.iter().map(|n| n.to_string()).collect();
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn contains(&self, name: &str) -> bool {
        self.selected.contains(name)
    }
}

/// 按名字跳转：在 `names`（显示顺序）中找以 `typed` 开头的项（不区分大小写），返回它的位置；`from` 为当前行。
///
/// 连按同一个字符（含只按了一个）时在以它开头的项之间轮换，从当前行的下一项找起；输入的是一段文字时从当前行
/// 找起，继续输入时停在原处（资源管理器的做法）。到底了从头找。
pub fn type_ahead(names: &[&str], from: Option<usize>, typed: &str) -> Option<usize> {
    let typed = typed.to_lowercase();
    let mut chars = typed.chars();
    let first = chars.next()?;
    let (prefix, start) = if chars.all(|c| c == first) {
        (first.to_string(), from.map_or(0, |i| i + 1))
    } else {
        (typed.clone(), from.unwrap_or(0))
    };
    let len = names.len();
    (0..len)
        .map(|k| (start + k) % len)
        .find(|&i| names[i].to_lowercase().starts_with(&prefix))
}

/// 当前目录的筛选：名称包含输入的文字即算匹配，不分大小写；文字中有 `*` 或 `?` 时按通配符匹配整个名称
/// （`*` 任意多个字符，`?` 一个字符，如 `*.log`、`access?.log`）。输入为空时都算匹配。
pub struct NameFilter {
    /// 小写的输入
    query: String,
    /// 按通配符匹配时的模式（小写，按字符拆开）
    glob: Option<Vec<char>>,
}

impl NameFilter {
    pub fn new(query: &str) -> Self {
        let query = query.to_lowercase();
        let glob = has_wildcard(&query).then(|| query.chars().collect());
        Self { query, glob }
    }

    pub fn matches(&self, name: &str) -> bool {
        if self.query.is_empty() {
            return true;
        }
        let name = name.to_lowercase();
        match &self.glob {
            Some(pattern) => wildcard(&name.chars().collect::<Vec<_>>(), pattern),
            None => name.contains(&self.query),
        }
    }
}

fn has_wildcard(query: &str) -> bool {
    query.contains(['*', '?'])
}

/// 通配符匹配整个名称：遇到不匹配时退回上一个 `*` 多吞一个字符，最坏为名称长度乘模式长度。
fn wildcard(name: &[char], pattern: &[char]) -> bool {
    let (mut n, mut p) = (0, 0);
    // 上一个 `*` 之后的模式位置与它已经吞到的名称位置
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p + 1, n));
                p += 1;
            }
            Some(&c) if c == '?' || c == name[n] => {
                n += 1;
                p += 1;
            }
            _ => match star {
                Some((after, from)) => {
                    star = Some((after, from + 1));
                    p = after;
                    n = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// “在终端中查找”写进终端的命令：在 `dir` 及其下各级目录中按名称查找（不分大小写），`query` 的含义与
/// [`NameFilter`] 相同（包含这段文字时前后加 `*`，其中的 `*?[\` 转义；有通配符时照用，`[`、`\` 转义）。
/// 两个参数按 POSIX shell 的单引号写（`dir` 只有常见字符时不加引号）。`query` 为空，或有控制字符、远程文件名中解码
/// 不了的字节（写进终端会变成按键或别的字符）时为 `None`。
pub fn find_command(dir: &str, query: &str) -> Option<String> {
    if dir.is_empty() || query.is_empty() || !typeable(dir) || !typeable(query) {
        return None;
    }
    let escape = |text: &str, special: &[char]| {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if special.contains(&c) {
                out.push('\\');
            }
            out.push(c);
        }
        out
    };
    let pattern = if has_wildcard(query) {
        escape(query, &['[', '\\'])
    } else {
        format!("*{}*", escape(query, &['*', '?', '[', '\\']))
    };
    Some(format!(
        "find {} -iname {}",
        shell_word(dir),
        shell_quote(&pattern)
    ))
}

/// “在终端中进入此目录”写进终端的命令：`cd 目录`，目录的写法同 [`find_command`]。不是以 `/` 开头的绝对路径
/// （Windows 服务器的 `/C:/…` 也不行），或有控制字符（换行等写进终端会变成按键）、远程文件名中解码不了的字节时为
/// `None`。
pub fn cd_command(dir: &str) -> Option<String> {
    let mut chars = dir.chars().skip(1);
    let windows_drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), None | Some('/'));
    if !dir.starts_with('/') || windows_drive || !typeable(dir) {
        return None;
    }
    Some(format!("cd {}", shell_word(dir)))
}

/// 能原样写进终端：没有控制字符（写进去会变成按键），没有远程文件名中解码不了的字节（会变成别的字符）。
fn typeable(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || termlet_core::sftp::raw_byte(c).is_some())
}

/// 写成 POSIX shell 的一个参数：只有常见字符（不以 `-` 开头）时原样，否则用单引号（见 [`shell_quote`]）。
fn shell_word(text: &str) -> String {
    let plain = !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+,:@".contains(c));
    if plain {
        text.to_string()
    } else {
        shell_quote(text)
    }
}

/// POSIX shell 的单引号：其中的 `'` 写成 `'\''`。
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// 从目录 `from` 回到它的上级目录 `to` 时，`from` 在 `to` 中的那一项的名称（回到上一级后选中它）。
/// `separators` 为路径的分隔符（远程只有 `/`，本机还有 `\`）；`from` 不在 `to` 之下时为 `None`。
pub fn child_toward(to: &str, from: &str, separators: &[char]) -> Option<String> {
    let rest = from.strip_prefix(to)?;
    let rest = if to.ends_with(separators) {
        rest
    } else {
        rest.strip_prefix(separators)?
    };
    let name = rest.split(separators).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_ignores_case_and_compares_numbers() {
        let mut names = vec!["b10", "z", "B2", "a", "file01", "file1", "File2"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["a", "B2", "b10", "file01", "file1", "File2", "z"]);
    }

    /// 排序测试用的一项：名称、是否文件夹、大小、修改时间、权限。
    type Item = (&'static str, bool, u64, Option<i64>, Option<&'static str>);

    fn sorted(items: &[Item], column: SftpSortColumn, descending: bool) -> Vec<&'static str> {
        let mut items = items.to_vec();
        sort_entries(&mut items, SftpSort { column, descending }, |i| {
            SortFields {
                is_dir: i.1,
                name: i.0,
                size: i.2,
                modified: i.3,
                mode: i.4,
            }
        });
        items.iter().map(|i| i.0).collect()
    }

    /// 两个文件夹、四个文件：大小、时间、权限各不相同，其中有相同的取值与缺的取值。
    const ITEMS: [Item; 6] = [
        ("b.txt", false, 300, Some(20), Some("-rw-r--r--")),
        ("src", true, 4096, Some(50), Some("drwxr-xr-x")),
        ("a.log", false, 300, None, None),
        ("C.bin", false, 9000, Some(10), Some("-rwxr-xr-x")),
        ("Docs", true, 0, Some(5), Some("drwx------")),
        ("z10", false, 1, Some(40), Some("-r--------")),
    ];

    #[test]
    fn default_sort_is_folders_then_names() {
        let mut entries = vec![("b.txt", false), ("z", true), ("a.txt", false), ("A", true)];
        sort_entries(&mut entries, SftpSort::default(), |(n, d)| SortFields {
            is_dir: *d,
            name: n,
            size: 0,
            modified: None,
            mode: None,
        });
        assert_eq!(
            entries.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            ["A", "z", "a.txt", "b.txt"]
        );
    }

    // 名称：自然顺序，降序整个倒过来；文件夹在前
    #[test]
    fn sort_by_name_both_ways() {
        use SftpSortColumn::Name;
        assert_eq!(
            sorted(&ITEMS, Name, false),
            ["Docs", "src", "a.log", "b.txt", "C.bin", "z10"]
        );
        assert_eq!(
            sorted(&ITEMS, Name, true),
            ["src", "Docs", "z10", "C.bin", "b.txt", "a.log"]
        );
    }

    // 大小：文件夹不看大小，彼此按名称；大小相同的按名称升序（降序时也是）
    #[test]
    fn sort_by_size_keeps_folders_by_name() {
        use SftpSortColumn::Size;
        assert_eq!(
            sorted(&ITEMS, Size, true),
            ["Docs", "src", "C.bin", "a.log", "b.txt", "z10"]
        );
        assert_eq!(
            sorted(&ITEMS, Size, false),
            ["Docs", "src", "z10", "a.log", "b.txt", "C.bin"]
        );
    }

    // 修改时间：文件夹也按时间；没有时间的放在最后（升降都是）
    #[test]
    fn sort_by_time_puts_missing_last() {
        use SftpSortColumn::Modified;
        assert_eq!(
            sorted(&ITEMS, Modified, true),
            ["src", "Docs", "z10", "b.txt", "C.bin", "a.log"]
        );
        assert_eq!(
            sorted(&ITEMS, Modified, false),
            ["Docs", "src", "C.bin", "b.txt", "z10", "a.log"]
        );
    }

    // 权限：按显示的写法逐个字符比较，权限少的在前；没有权限的放在最后（升降都是）
    #[test]
    fn sort_by_mode_compares_the_text() {
        use SftpSortColumn::Mode;
        assert_eq!(
            sorted(&ITEMS, Mode, false),
            ["Docs", "src", "z10", "b.txt", "C.bin", "a.log"]
        );
        assert_eq!(
            sorted(&ITEMS, Mode, true),
            ["src", "Docs", "C.bin", "b.txt", "z10", "a.log"]
        );
    }

    // 取值相同时按名称升序兜底；名称只差大小写时按原始写法，与原来的先后无关（排序稳定、可重复）
    #[test]
    fn ties_fall_back_to_names_whatever_the_input_order() {
        let same: [Item; 4] = [
            ("b", false, 7, Some(1), Some("-rw-r--r--")),
            ("B", false, 7, Some(1), Some("-rw-r--r--")),
            ("a10", false, 7, Some(1), Some("-rw-r--r--")),
            ("a9", false, 7, Some(1), Some("-rw-r--r--")),
        ];
        let mut reversed = same;
        reversed.reverse();
        for column in [
            SftpSortColumn::Size,
            SftpSortColumn::Modified,
            SftpSortColumn::Mode,
        ] {
            for descending in [false, true] {
                assert_eq!(
                    sorted(&same, column, descending),
                    ["a9", "a10", "B", "b"],
                    "{column:?} {descending}"
                );
                assert_eq!(
                    sorted(&reversed, column, descending),
                    ["a9", "a10", "B", "b"]
                );
            }
        }
        assert_eq!(
            sorted(&reversed, SftpSortColumn::Name, false),
            ["a9", "a10", "B", "b"]
        );
        assert_eq!(
            sorted(&same, SftpSortColumn::Name, true),
            ["b", "B", "a10", "a9"]
        );
    }

    // 点表头：同一列切换升降；换列时名称、权限从升序开始，大小、修改时间从降序开始
    #[test]
    fn toggling_starts_in_the_natural_direction() {
        use SftpSortColumn::*;
        let sort = |column, descending| SftpSort { column, descending };
        let name_asc = SftpSort::default();
        assert_eq!(name_asc, sort(Name, false));
        assert_eq!(sort_toggled(name_asc, Name), sort(Name, true));
        assert_eq!(sort_toggled(sort(Name, true), Name), name_asc);
        assert_eq!(sort_toggled(name_asc, Size), sort(Size, true));
        assert_eq!(sort_toggled(name_asc, Modified), sort(Modified, true));
        assert_eq!(sort_toggled(name_asc, Mode), sort(Mode, false));
        assert_eq!(sort_toggled(sort(Size, true), Size), sort(Size, false));
        assert_eq!(
            sort_toggled(sort(Size, false), Modified),
            sort(Modified, true)
        );
        assert_eq!(sort_toggled(sort(Modified, true), Name), name_asc);
        assert_eq!(sort_toggled(sort(Mode, true), Name), name_asc);
    }

    #[test]
    fn hidden_characters_are_made_visible() {
        assert_eq!(
            visible_name("report\u{202e}fdp.exe"),
            "report<U+202E>fdp.exe"
        );
        assert_eq!(visible_name("a\nb"), "a<U+000A>b");
        assert_eq!(visible_name("正常.txt"), "正常.txt");
        // 远程文件名中解码不了的字节（GBK 的“中”在 UTF-8 的主机上）
        assert_eq!(visible_name("\u{10FED6}\u{10FED0}.txt"), "<0xD6><0xD0>.txt");
    }

    #[test]
    fn sizes_use_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn click_shift_and_toggle() {
        let names = ["a", "b", "c", "d"];
        let mut s = Selection::default();
        s.click(&names, "b", ClickMods::default());
        s.click(
            &names,
            "d",
            ClickMods {
                shift: true,
                toggle: false,
            },
        );
        assert_eq!(s.selected.len(), 3);
        assert_eq!(s.anchor.as_deref(), Some("b"), "Shift 不改变锚点");
        s.click(
            &names,
            "c",
            ClickMods {
                shift: false,
                toggle: true,
            },
        );
        assert!(!s.contains("c"));
        assert_eq!(s.anchor.as_deref(), Some("c"));
        s.click(&names, "a", ClickMods::default());
        assert_eq!(s.selected.len(), 1);
        assert_eq!(s.cursor.as_deref(), Some("a"), "单击的项是当前行");
    }

    #[test]
    fn keyboard_moves_select_extend_and_keep() {
        let names = ["a", "b", "c", "d"];
        let mut s = Selection::default();
        s.move_to(&names, "b", KeyMove::Select);
        assert_eq!(s.selected, BTreeSet::from(["b".into()]));
        // Shift：从锚点连续选择，锚点不变
        s.move_to(&names, "d", KeyMove::Extend);
        assert_eq!(s.selected.len(), 3);
        assert_eq!(s.anchor.as_deref(), Some("b"));
        s.move_to(&names, "a", KeyMove::Extend);
        assert_eq!(
            s.selected,
            BTreeSet::from(["a".into(), "b".into()]),
            "越过锚点反向选择"
        );
        // Ctrl：只移动当前行，再用 Ctrl+空格增减
        s.move_to(&names, "d", KeyMove::Cursor);
        assert_eq!(s.cursor.as_deref(), Some("d"));
        assert_eq!(s.selected.len(), 2);
        s.toggle_cursor(&names);
        assert!(s.contains("d"));
        s.toggle_cursor(&names);
        assert!(!s.contains("d"));
    }

    #[test]
    fn keyboard_on_parent_row_selects_nothing() {
        let names = ["a", "b", "c"];
        let mut s = Selection::default();
        s.move_to(&names, "b", KeyMove::Select);
        s.move_to(&names, "..", KeyMove::Select);
        assert!(s.selected.is_empty(), "停在“..”上不选中任何项");
        assert_eq!(s.cursor.as_deref(), Some(".."));
        s.toggle_cursor(&names);
        assert!(s.selected.is_empty(), "“..”不能选中");
        // 从“..”向下连续选择：没有锚点，从到达的项开始
        s.move_to(&names, "a", KeyMove::Extend);
        assert_eq!(s.selected, BTreeSet::from(["a".into()]));
        // 从下面连续选择到“..”：到第一项为止
        s.move_to(&names, "c", KeyMove::Select);
        s.move_to(&names, "..", KeyMove::Extend);
        assert_eq!(s.selected.len(), 3);
        assert_eq!(s.cursor.as_deref(), Some(".."));
    }

    #[test]
    fn type_ahead_jumps_and_cycles() {
        let names = ["bin", "boot", "dev", "Docs", "etc", "build.sh"];
        assert_eq!(type_ahead(&names, None, "d"), Some(2));
        // 连按同一个字母：在以它开头的项之间轮换，到底了从头找
        assert_eq!(type_ahead(&names, Some(2), "d"), Some(3));
        assert_eq!(type_ahead(&names, Some(3), "dd"), Some(2));
        // 一段文字：从当前行找起，不区分大小写
        assert_eq!(type_ahead(&names, Some(0), "bo"), Some(1));
        assert_eq!(
            type_ahead(&names, Some(1), "boo"),
            Some(1),
            "继续输入停在原处"
        );
        assert_eq!(type_ahead(&names, Some(1), "bu"), Some(5));
        assert_eq!(type_ahead(&names, Some(0), "DOC"), Some(3));
        assert_eq!(type_ahead(&names, Some(0), "x"), None);
        assert_eq!(type_ahead(&[], None, "a"), None);
    }

    #[test]
    fn filter_contains_or_wildcard() {
        let matches = |query: &str, name: &str| NameFilter::new(query).matches(name);
        // 包含，不分大小写；空的都匹配
        assert!(matches("log", "Access.LOG"));
        assert!(matches("", "anything"));
        assert!(!matches("log", "app.txt"));
        assert!(matches("日志", "运行日志.txt"));
        // 有 * 或 ? 时匹配整个名称
        assert!(matches("*.log", "error.log"));
        assert!(!matches("*.log", "error.log.1"), "整个名称");
        assert!(!matches("*.log", "catalog"));
        assert!(matches("access?.log", "access1.LOG"));
        assert!(!matches("access?.log", "access.log"));
        assert!(matches("a*b*c", "aXXbYYbc"), "退回重试");
        assert!(matches("*", ""));
        assert!(matches("**a**", "bab"));
        assert!(!matches("a*", "ba"));
        // [ 等不是通配符
        assert!(matches("[1]", "log[1].txt"));
        assert!(!matches("[1]", "log1.txt"));
    }

    #[test]
    fn find_command_quotes_for_the_shell() {
        assert_eq!(
            find_command(".", "log").as_deref(),
            Some("find . -iname '*log*'")
        );
        assert_eq!(
            find_command("/var/log", "*.gz").as_deref(),
            Some("find /var/log -iname '*.gz'")
        );
        // 包含的文字中的方括号、反斜杠当作普通字符
        assert_eq!(
            find_command(".", r"x[1]\y").as_deref(),
            Some(r"find . -iname '*x\[1]\\y*'")
        );
        // 有通配符时 * ? 照用，[ 与 \ 转义
        assert_eq!(
            find_command(".", "[x]*.log").as_deref(),
            Some(r"find . -iname '\[x]*.log'")
        );
        // 单引号、空格、中文与 $ 等：目录也加引号，其中的 ' 写成 '\''
        assert_eq!(
            find_command("/home/me/it's mine", "王's $x").as_deref(),
            Some(r"find '/home/me/it'\''s mine' -iname '*王'\''s $x*'")
        );
        assert_eq!(
            find_command("/srv/$(rm -rf ~)", "a").as_deref(),
            Some("find '/srv/$(rm -rf ~)' -iname '*a*'")
        );
        // 写进终端会变成按键的字符、解码不了的字节、空的：不给命令
        assert_eq!(find_command(".", "a\rb"), None);
        assert_eq!(find_command("/x\u{1b}[2J", "a"), None);
        assert_eq!(find_command("/\u{10FED6}", "a"), None);
        assert_eq!(find_command(".", ""), None);
        assert_eq!(find_command("", "a"), None);
    }

    #[test]
    fn cd_command_quotes_for_the_shell() {
        // 只有常见字符时不加引号
        assert_eq!(cd_command("/").as_deref(), Some("cd /"));
        assert_eq!(
            cd_command("/var/log/nginx-1.2_old").as_deref(),
            Some("cd /var/log/nginx-1.2_old")
        );
        // 空格、双引号、$、反引号、分号、通配符、~、中文：整个放进单引号，shell 不展开、不拆开
        assert_eq!(
            cd_command("/srv/my app").as_deref(),
            Some("cd '/srv/my app'")
        );
        assert_eq!(
            cd_command(r#"/srv/"x" $HOME `id` a;b *?[c] ~"#).as_deref(),
            Some(r#"cd '/srv/"x" $HOME `id` a;b *?[c] ~'"#)
        );
        assert_eq!(
            cd_command("/srv/$(rm -rf ~)").as_deref(),
            Some("cd '/srv/$(rm -rf ~)'")
        );
        assert_eq!(
            cd_command("/home/王/文档").as_deref(),
            Some("cd '/home/王/文档'")
        );
        // 单引号写成 '\''，反斜杠在单引号中照原样
        assert_eq!(
            cd_command(r"/home/me/it's mine\x").as_deref(),
            Some(r"cd '/home/me/it'\''s mine\x'")
        );
        assert_eq!(cd_command("/'").as_deref(), Some(r"cd '/'\'''"));
        // 换行、回车、Esc 等控制字符与解码不了的字节写进终端会变成按键或别的字符：不给命令
        assert_eq!(cd_command("/srv/a\nb"), None);
        assert_eq!(cd_command("/srv/a\rb"), None);
        assert_eq!(cd_command("/x\u{1b}[2J"), None);
        assert_eq!(cd_command("/\u{10FED6}"), None);
        // 不是绝对路径的、Windows 服务器的盘符路径
        assert_eq!(cd_command(""), None);
        assert_eq!(cd_command("srv"), None);
        assert_eq!(cd_command("/C:/Users"), None);
        assert_eq!(cd_command("/d:"), None);
        assert_eq!(cd_command("/data:2").as_deref(), Some("cd /data:2"));
    }

    #[test]
    fn child_toward_parent() {
        let remote = ['/'];
        assert_eq!(
            child_toward("/", "/home/x", &remote).as_deref(),
            Some("home")
        );
        assert_eq!(
            child_toward("/home", "/home/x/y", &remote).as_deref(),
            Some("x")
        );
        assert_eq!(
            child_toward("/home", "/homework", &remote),
            None,
            "不是它的下级"
        );
        assert_eq!(child_toward("/a", "/b/c", &remote), None);
        assert_eq!(child_toward("/a", "/a", &remote), None);
        // 远程的名称中可以有反斜杠
        assert_eq!(
            child_toward("/a", r"/a/x\y", &remote).as_deref(),
            Some(r"x\y")
        );
        let local = ['\\', '/'];
        assert_eq!(
            child_toward(r"C:\Users", r"C:\Users\me\Downloads", &local).as_deref(),
            Some("me")
        );
        assert_eq!(
            child_toward(r"C:\", r"C:\Users", &local).as_deref(),
            Some("Users")
        );
    }
}
