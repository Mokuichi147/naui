//! Syntax highlighting worked out in the crate, for macOS and Windows (Linux has
//! GtkSourceView's own, and the Web shows no colors).
//!
//! syntect reads the text with the Sublime Text grammars it bundles, through
//! fancy-regex (pure Rust, so it builds for every target naui has). Its scopes are
//! sorted into a few [`Kind`]s, which each platform paints in its own colors.
//!
//! [`Highlighter`] keeps the parser's state at the start of every line. When the
//! text changes it compares the new text with the old one, parses again from the
//! first line that changed and stops at the first line after the change whose
//! starting state is the one it had before: what follows is colored as it was.

// macOS のほかでは単体テストのためだけに組むので、使われない項目がある。
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// What a piece of code is, which decides its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Comment,
    String,
    Keyword,
    /// Numbers and the language's own constants (`true`, `null`).
    Constant,
    Type,
    Function,
    /// Attributes, annotations, preprocessor lines and the attributes of markup tags.
    Attribute,
}

/// A part of the text to color again: everything in `range` (bytes, whole lines) takes
/// the plain color, then each of `spans` its [`Kind`]'s.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Paint {
    pub(crate) range: Range<usize>,
    pub(crate) spans: Vec<(Range<usize>, Kind)>,
}

fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// The grammar for `language`: a file extension (`rs`), a file name (`main.rs`,
/// `Makefile`) or the language's name (`Rust`, `python`).
pub(crate) fn find_syntax(language: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = syntaxes();
    let language = language.trim();
    if language.is_empty() {
        return None;
    }
    syntaxes
        .find_syntax_by_token(language)
        .or_else(|| {
            let (_, extension) = language.rsplit_once('.')?;
            syntaxes.find_syntax_by_token(extension)
        })
        .filter(|syntax| syntax.name != "Plain Text")
}

/// Scopes sorted into kinds, most specific first. `None` keeps the plain color and
/// stops the search (operators are not colored, even inside a colored scope).
fn rules() -> &'static [(Scope, Option<Kind>)] {
    static RULES: OnceLock<Vec<(Scope, Option<Kind>)>> = OnceLock::new();
    RULES.get_or_init(|| {
        let table: &[(&str, Option<Kind>)] = &[
            ("comment", Some(Kind::Comment)),
            ("string", Some(Kind::String)),
            ("constant.character", Some(Kind::String)),
            ("markup.raw", Some(Kind::String)),
            ("constant.numeric", Some(Kind::Constant)),
            ("constant.language", Some(Kind::Constant)),
            ("keyword.operator", None),
            ("keyword", Some(Kind::Keyword)),
            ("storage", Some(Kind::Keyword)),
            ("variable.language", Some(Kind::Keyword)),
            ("entity.name.tag", Some(Kind::Keyword)),
            ("markup.heading", Some(Kind::Keyword)),
            ("entity.name.type", Some(Kind::Type)),
            ("entity.name.class", Some(Kind::Type)),
            ("entity.name.struct", Some(Kind::Type)),
            ("entity.name.enum", Some(Kind::Type)),
            ("entity.name.union", Some(Kind::Type)),
            ("entity.name.trait", Some(Kind::Type)),
            ("entity.name.interface", Some(Kind::Type)),
            ("entity.other.inherited-class", Some(Kind::Type)),
            ("support.type", Some(Kind::Type)),
            ("support.class", Some(Kind::Type)),
            ("entity.name.function", Some(Kind::Function)),
            ("support.function", Some(Kind::Function)),
            ("variable.function", Some(Kind::Function)),
            ("markup.underline.link", Some(Kind::Function)),
            ("entity.other.attribute-name", Some(Kind::Attribute)),
            ("meta.annotation", Some(Kind::Attribute)),
            ("meta.attribute", Some(Kind::Attribute)),
            ("meta.preprocessor", Some(Kind::Attribute)),
        ];
        table
            .iter()
            .map(|(name, kind)| (Scope::new(name).expect("a valid scope"), *kind))
            .collect()
    })
}

/// The kind of the innermost scope of `stack` that has one.
fn classify(stack: &ScopeStack) -> Option<Kind> {
    let rules = rules();
    for scope in stack.as_slice().iter().rev() {
        if let Some((_, kind)) = rules.iter().find(|(rule, _)| rule.is_prefix_of(*scope)) {
            return *kind;
        }
    }
    None
}

/// The parser's state at the start of a line.
#[derive(Clone, PartialEq)]
struct LineStart {
    parse: ParseState,
    scopes: ScopeStack,
}

/// Colors a text and follows its changes. See the module's documentation.
pub(crate) struct Highlighter {
    syntax: Option<&'static SyntaxReference>,
    /// The text as last colored.
    text: String,
    /// The state at the start of each line of `text` (one more line than it has
    /// newlines), with a grammar.
    starts: Vec<LineStart>,
    /// Whether `text` is the text shown (false until the first update after
    /// [`invalidate`](Self::invalidate)).
    known: bool,
}

impl Highlighter {
    pub(crate) fn new() -> Highlighter {
        Highlighter {
            syntax: None,
            text: String::new(),
            starts: Vec::new(),
            known: false,
        }
    }

    /// Changes the grammar. The next [`update`](Self::update) colors the whole text.
    pub(crate) fn set_syntax(&mut self, syntax: Option<&'static SyntaxReference>) {
        self.syntax = syntax;
        self.invalidate();
    }

    /// Forgets the text, so the next [`update`](Self::update) colors all of it (after
    /// the platform replaced the text with its attributes).
    pub(crate) fn invalidate(&mut self) {
        self.text.clear();
        self.starts.clear();
        self.known = false;
    }

    /// Takes the text as it is now and returns what to color again, or `None` when
    /// nothing changed. Without a grammar the lines that changed are returned with no
    /// spans, to be given the plain color (and the plain format, where text can be
    /// pasted with one).
    pub(crate) fn update(&mut self, text: &str) -> Option<Paint> {
        if self.known && text == self.text {
            return None;
        }
        let Some(syntax) = self.syntax else {
            let range = if self.known {
                changed_lines(&self.text, text)
            } else {
                0..text.len()
            };
            self.text.clear();
            self.text.push_str(text);
            self.known = true;
            return Some(Paint {
                range,
                spans: Vec::new(),
            });
        };
        let first_time = self.starts.is_empty();
        // 変わった部分は、前のテキストと共通の頭と尻尾に挟まれた所。
        let (first_line, from, changed_end) = if first_time {
            (0, 0, text.len())
        } else {
            let prefix = common_prefix(&self.text, text);
            let suffix =
                common_suffix(&self.text, text).min(self.text.len().min(text.len()) - prefix);
            let from = text[..prefix].rfind('\n').map_or(0, |i| i + 1);
            (
                text[..from].matches('\n').count(),
                from,
                text.len() - suffix,
            )
        };
        let new_lines = text.matches('\n').count() + 1;
        let delta = new_lines as isize - self.starts.len() as isize;

        let syntaxes = syntaxes();
        let mut start = match self.starts.get(first_line) {
            Some(start) => start.clone(),
            None => LineStart {
                parse: ParseState::new(syntax),
                scopes: ScopeStack::new(),
            },
        };
        let mut new_starts: Vec<LineStart> = Vec::new();
        let mut spans: Vec<(Range<usize>, Kind)> = Vec::new();
        let mut line_start = from;
        let mut line = first_line;
        // 前の行頭の状態を使い続ける行の、前のテキストでの番号。
        let mut kept_from: Option<usize> = None;
        let end = loop {
            // 変わった部分より後ろの行で、行頭の状態が前と同じなら、そこから先は前のまま。
            if !first_time && line > first_line && line_start >= changed_end {
                let old = line as isize - delta;
                if old >= 0 && self.starts.get(old as usize) == Some(&start) {
                    kept_from = Some(old as usize);
                    break line_start;
                }
            }
            new_starts.push(start.clone());
            let newline = text[line_start..].find('\n');
            let line_end = newline.map_or(text.len(), |i| line_start + i + 1);
            let ops = start
                .parse
                .parse_line(&text[line_start..line_end], syntaxes)
                .unwrap_or_default();
            let mut at = 0;
            for (position, op) in ops {
                let kind = classify(&start.scopes);
                push_span(&mut spans, line_start + at..line_start + position, kind);
                at = position;
                let _ = start.scopes.apply(&op);
            }
            push_span(
                &mut spans,
                line_start + at..line_end,
                classify(&start.scopes),
            );
            if newline.is_none() {
                break text.len();
            }
            line_start = line_end;
            line += 1;
        };

        let mut starts = std::mem::take(&mut self.starts);
        let tail = match kept_from {
            Some(old) => starts.split_off(old),
            None => Vec::new(),
        };
        starts.truncate(first_line);
        starts.extend(new_starts);
        starts.extend(tail);
        debug_assert_eq!(starts.len(), new_lines);
        self.starts = starts;
        self.text.clear();
        self.text.push_str(text);
        self.known = true;
        Some(Paint {
            range: from..end,
            spans,
        })
    }
}

/// The whole lines of `new` that differ from `old`.
fn changed_lines(old: &str, new: &str) -> Range<usize> {
    let prefix = common_prefix(old, new);
    let suffix = common_suffix(old, new).min(old.len().min(new.len()) - prefix);
    let from = new[..prefix].rfind('\n').map_or(0, |i| i + 1);
    let changed_end = new.len() - suffix;
    let to = new[changed_end..]
        .find('\n')
        .map_or(new.len(), |i| changed_end + i + 1);
    from..to.max(from)
}

/// Adds `range` as `kind` to `spans`, joining it to the previous span when they touch
/// and have the same kind.
fn push_span(spans: &mut Vec<(Range<usize>, Kind)>, range: Range<usize>, kind: Option<Kind>) {
    let Some(kind) = kind else { return };
    if range.is_empty() {
        return;
    }
    if let Some((last, last_kind)) = spans.last_mut() {
        if *last_kind == kind && last.end == range.start {
            last.end = range.end;
            return;
        }
    }
    spans.push((range, kind));
}

/// The length in bytes of what `a` and `b` start with in common, at a character
/// boundary of both.
pub(crate) fn common_prefix(a: &str, b: &str) -> usize {
    let mut n = a
        .as_bytes()
        .iter()
        .zip(b.as_bytes())
        .take_while(|(x, y)| x == y)
        .count();
    while !a.is_char_boundary(n) || !b.is_char_boundary(n) {
        n -= 1;
    }
    n
}

/// The length in bytes of what `a` and `b` end with in common, at a character
/// boundary of both.
pub(crate) fn common_suffix(a: &str, b: &str) -> usize {
    let mut n = a
        .as_bytes()
        .iter()
        .rev()
        .zip(b.as_bytes().iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    while !a.is_char_boundary(a.len() - n) || !b.is_char_boundary(b.len() - n) {
        n -= 1;
    }
    n
}

/// Byte offsets of a text turned into UTF-16 offsets (what `NSString` counts in),
/// walking forward only.
pub(crate) struct Utf16Cursor<'a> {
    text: &'a str,
    byte: usize,
    unit: usize,
}

impl<'a> Utf16Cursor<'a> {
    pub(crate) fn new(text: &'a str) -> Utf16Cursor<'a> {
        Utf16Cursor {
            text,
            byte: 0,
            unit: 0,
        }
    }

    /// The UTF-16 offset of byte `byte`, which is no smaller than the last one asked
    /// for.
    pub(crate) fn to(&mut self, byte: usize) -> usize {
        debug_assert!(byte >= self.byte);
        self.unit += self.text[self.byte..byte]
            .chars()
            .map(char::len_utf16)
            .sum::<usize>();
        self.byte = byte;
        self.unit
    }
}

/// `paint` with its offsets in UTF-16 units of `text`.
pub(crate) fn paint_utf16(text: &str, paint: &Paint) -> Paint {
    let mut cursor = Utf16Cursor::new(text);
    let start = cursor.to(paint.range.start);
    let mut spans = Vec::with_capacity(paint.spans.len());
    for (range, kind) in &paint.spans {
        let from = cursor.to(range.start);
        spans.push((from..cursor.to(range.end), *kind));
    }
    Paint {
        range: start..cursor.to(paint.range.end),
        spans,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rust() -> Highlighter {
        let mut highlighter = Highlighter::new();
        highlighter.set_syntax(find_syntax("rs"));
        highlighter
    }

    /// The text of each span, with its kind.
    fn pieces<'a>(text: &'a str, paint: &Paint) -> Vec<(&'a str, Kind)> {
        paint
            .spans
            .iter()
            .map(|(range, kind)| (&text[range.clone()], *kind))
            .collect()
    }

    /// The spans the whole text would have, colored from scratch.
    fn fresh(text: &str) -> Vec<(Range<usize>, Kind)> {
        rust().update(text).expect("colored").spans
    }

    #[test]
    fn languages_are_found_by_extension_file_name_and_name() {
        assert_eq!(find_syntax("rs").unwrap().name, "Rust");
        assert_eq!(find_syntax("main.rs").unwrap().name, "Rust");
        assert_eq!(find_syntax("Rust").unwrap().name, "Rust");
        assert_eq!(find_syntax("python").unwrap().name, "Python");
        assert_eq!(find_syntax("py").unwrap().name, "Python");
        assert_eq!(find_syntax("Makefile").unwrap().name, "Makefile");
        assert!(find_syntax("").is_none());
        assert!(find_syntax("txt").is_none());
        assert!(find_syntax("no-such-language").is_none());
    }

    #[test]
    fn rust_is_sorted_into_kinds() {
        let text = "// note\nfn main() {\n    let s = \"hi\"; 42\n}\n";
        let paint = rust().update(text).unwrap();
        assert_eq!(paint.range, 0..text.len());
        let pieces = pieces(text, &paint);
        assert!(pieces.contains(&("// note\n", Kind::Comment)), "{pieces:?}");
        assert!(pieces.contains(&("fn", Kind::Keyword)), "{pieces:?}");
        assert!(pieces.contains(&("main", Kind::Function)), "{pieces:?}");
        assert!(pieces.contains(&("let", Kind::Keyword)), "{pieces:?}");
        assert!(pieces.contains(&("\"hi\"", Kind::String)), "{pieces:?}");
        assert!(pieces.contains(&("42", Kind::Constant)), "{pieces:?}");
        // 演算子は色を付けない。
        assert!(
            !pieces.iter().any(|(piece, _)| piece.contains('=')),
            "{pieces:?}"
        );
    }

    #[test]
    fn nothing_without_a_change() {
        let mut highlighter = rust();
        assert!(highlighter.update("fn main() {}").is_some());
        assert_eq!(highlighter.update("fn main() {}"), None);
    }

    #[test]
    fn without_a_grammar_the_changed_lines_are_plain() {
        let mut highlighter = Highlighter::new();
        let text = "fn a() {}\nfn b() {}\nfn c() {}\n";
        let paint = highlighter.update(text).unwrap();
        assert_eq!(
            paint,
            Paint {
                range: 0..text.len(),
                spans: Vec::new()
            }
        );
        assert_eq!(highlighter.update(text), None);
        let changed = "fn a() {}\nfn bee() {}\nfn c() {}\n";
        let paint = highlighter.update(changed).unwrap();
        assert_eq!(&changed[paint.range.clone()], "fn bee() {}\n");
        assert!(paint.spans.is_empty());
        // 末尾に足した文字も、消した行も。
        let paint = highlighter.update("fn a() {}\n").unwrap();
        assert_eq!(paint.range, 10..10);
        let paint = highlighter.update("fn a() {}\nx").unwrap();
        assert_eq!(paint.range, 10..11);
        // 文法を入れれば全体を塗る。
        highlighter.set_syntax(find_syntax("rs"));
        let paint = highlighter.update("fn a() {}\nx").unwrap();
        assert_eq!(paint.range, 0..11);
        assert!(!paint.spans.is_empty());
    }

    #[test]
    fn a_change_in_one_line_colors_that_line_only() {
        let mut highlighter = rust();
        let before = "fn a() {}\nfn b() {}\nfn c() {}\n";
        highlighter.update(before).unwrap();
        let after = "fn a() {}\nfn bee() {}\nfn c() {}\n";
        let paint = highlighter.update(after).unwrap();
        assert_eq!(&after[paint.range.clone()], "fn bee() {}\n");
        assert!(pieces(after, &paint).contains(&("bee", Kind::Function)));
    }

    #[test]
    fn opening_a_comment_colors_on_to_the_end() {
        let mut highlighter = rust();
        let before = "fn a() {}\nfn b() {}\nfn c() {}\n";
        highlighter.update(before).unwrap();
        let after = "/* fn a() {}\nfn b() {}\nfn c() {}\n";
        let paint = highlighter.update(after).unwrap();
        assert_eq!(paint.range, 0..after.len());
        assert_eq!(pieces(after, &paint), vec![(after, Kind::Comment)]);
        // 閉じれば、後ろの行は元の色へ戻る。
        let closed = "/* fn a() {} */\nfn b() {}\nfn c() {}\n";
        let paint = highlighter.update(closed).unwrap();
        assert_eq!(paint.range, 0..closed.len());
        assert_eq!(paint.spans, fresh(closed));
    }

    #[test]
    fn lines_added_and_removed_keep_the_rest() {
        let mut highlighter = rust();
        let before = "fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\n";
        highlighter.update(before).unwrap();
        // 足した行から塗り直し、行頭の状態が前と揃った所で止まる (最後の行までは行かない)。
        let added = "fn a() {}\nfn x() {}\nfn y() {}\nfn b() {}\nfn c() {}\nfn d() {}\n";
        let paint = highlighter.update(added).unwrap();
        assert_eq!(paint.range.start, 10);
        assert!(
            paint.range.end >= 30 && paint.range.end < added.len(),
            "{paint:?}"
        );
        let removed = "fn a() {}\nfn d() {}\n";
        let paint = highlighter.update(removed).unwrap();
        assert_eq!(paint.range.start, 10);
        // 行頭の状態の数は、最初から塗ったときと同じ。
        let mut again = rust();
        again.update(removed).unwrap();
        assert!(again.starts == highlighter.starts);
    }

    /// Each byte's kind, colored from scratch.
    fn fresh_colors(text: &str) -> Vec<Option<Kind>> {
        let mut colors = vec![None; text.len()];
        for (range, kind) in fresh(text) {
            for c in &mut colors[range] {
                *c = Some(kind);
            }
        }
        colors
    }

    /// Follows a series of texts as a platform does, keeping each byte's color where
    /// it was and painting what [`Highlighter::update`] returns, and checks that the
    /// colors always end up as coloring from scratch gives.
    fn follow(steps: &[&str]) {
        let mut highlighter = rust();
        let mut shown = String::new();
        // 色が決まっていない (挿入されたばかりの) バイトは None。
        let mut colors: Vec<Option<Option<Kind>>> = Vec::new();
        for &text in steps {
            let prefix = common_prefix(&shown, text);
            let suffix = common_suffix(&shown, text).min(shown.len().min(text.len()) - prefix);
            let mut next = colors[..prefix].to_vec();
            next.resize(text.len() - suffix, None);
            next.extend_from_slice(&colors[shown.len() - suffix..]);
            colors = next;
            if let Some(paint) = highlighter.update(text) {
                for c in &mut colors[paint.range.clone()] {
                    *c = Some(None);
                }
                for (range, kind) in &paint.spans {
                    assert!(paint.range.start <= range.start && range.end <= paint.range.end);
                    for c in &mut colors[range.clone()] {
                        *c = Some(Some(*kind));
                    }
                }
            }
            shown = text.to_string();
            let expected: Vec<_> = fresh_colors(text).into_iter().map(Some).collect();
            assert_eq!(colors, expected, "after {text:?}");
        }
    }

    #[test]
    fn following_edits_ends_as_coloring_from_scratch() {
        follow(&[
            "",
            "f",
            "fn",
            "fn main() {\n",
            "fn main() {\n    let s = \"a\n",
            "fn main() {\n    let s = \"a\";\n}\n",
            "// 日本語 🎉\nfn main() {\n    let s = \"a\";\n}\n",
            "/* 日本語 🎉\nfn main() {\n    let s = \"a\";\n}\n",
            "/* 日本語 🎉 */\nfn main() {\n    let s = \"a\";\n}\n",
            "/* 日本語 🎉 */\nfn main() {\n    let s = \"a\";\n}",
            "fn main() {}",
            "fn main() {}\n\n\n",
            "\n\n\nfn main() {}\n\n\n",
            "\nfn main() {}\n\n\n",
            "",
        ]);
    }

    #[test]
    fn following_typing_one_character_at_a_time() {
        let text =
            "#[derive(Debug)]\nstruct A { b: u8 } // 型\nfn c() -> &'static str { r\"x\" }\n";
        let mut steps = vec![""];
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        for &end in &ends {
            steps.push(&text[..end]);
        }
        // 後ろから 1 文字ずつ消す。
        for &end in ends.iter().rev().skip(1) {
            steps.push(&text[..end]);
        }
        steps.push("");
        follow(&steps);
    }

    #[test]
    fn utf16_offsets_count_surrogate_pairs() {
        let text = "// 日本語 🎉\nlet";
        let paint = rust().update(text).unwrap();
        let utf16 = paint_utf16(text, &paint);
        let units: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(utf16.range, 0..units.len());
        for ((bytes, kind), (u, kind16)) in paint.spans.iter().zip(&utf16.spans) {
            assert_eq!(kind, kind16);
            assert_eq!(
                String::from_utf16(&units[u.clone()]).unwrap(),
                &text[bytes.clone()]
            );
        }
    }

    #[test]
    fn common_ends_stop_at_character_boundaries() {
        // 「あ」(E3 81 82) と「い」(E3 81 84) は先頭の 2 バイトが同じ。
        assert_eq!(common_prefix("xあ", "xい"), 1);
        assert_eq!(common_suffix("aあ", "bあ"), 3);
        // 「あ」(E3 81 82) と「㄂」(E3 84 82) は最後の 1 バイトだけが同じ。文字の途中では切らない。
        assert_eq!(common_suffix("\u{3042}", "\u{3102}"), 0);
    }
}
