// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a `.deb`'s maintainer scripts as shell, without running them, to
//! answer one question for the setuid check (setuid.rs): could this script
//! change a given file? It knows quotes, substitutions, here-documents,
//! `if`/`for`/`case`, functions and variables with fixed values. Whatever
//! it can't follow counts as "could": the louder answer.

use std::collections::{BTreeMap, BTreeSet};

/// One maintainer script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub name: String,
    pub text: String,
    /// The whole text was read (not cut short, not unreadable).
    pub whole: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Lit(String),
    /// Anything without a `/` (`*`, `?`, `[…]`, `$(basename …)`).
    Glob,
    /// Anything at all.
    Any,
    Var {
        name: String,
        quoted: bool,
    },
}

/// One shell word: its parts, and how it was written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Word {
    parts: Vec<Part>,
    pub raw: String,
}

impl Word {
    fn push(&mut self, c: char) {
        if let Some(Part::Lit(s)) = self.parts.last_mut() {
            s.push(c);
        } else {
            self.parts.push(Part::Lit(c.to_string()));
        }
    }

    /// Its text, when nothing in it is filled in by the shell.
    pub fn literal(&self) -> Option<String> {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                Part::Lit(s) => out.push_str(s),
                _ => return None,
            }
        }
        Some(out)
    }
}

#[derive(Debug, Clone)]
enum Kind {
    Word(Word),
    Op(&'static str),
    Newline,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: Kind,
    line: usize,
}

const OPS: &[&str] = &[
    ";;&", "&>>", "<<<", "<<-", ";;", ";&", "&&", "||", "|&", "&>", "<<", "<>", "<&", ">>", ">|",
    ">&", ";", "&", "|", "<", ">", "(", ")",
];
const MAX_DEPTH: usize = 20;

struct Lexer {
    c: Vec<char>,
    i: usize,
    line: usize,
    depth: usize,
    /// The commands inside `$(…)` and backquotes.
    subs: Vec<Vec<Tok>>,
    /// Variables something other than a plain assignment changes.
    changed: Vec<String>,
}

type Res<T> = Result<T, String>;

impl Lexer {
    fn new(text: &str, line: usize, depth: usize) -> Lexer {
        Lexer {
            c: text.chars().collect(),
            i: 0,
            line,
            depth,
            subs: Vec::new(),
            changed: Vec::new(),
        }
    }

    fn at(&self, ahead: usize) -> Option<char> {
        self.c.get(self.i + ahead).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.at(0)?;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn op(&self) -> Option<&'static str> {
        OPS.iter()
            .find(|o| o.chars().enumerate().all(|(n, c)| self.at(n) == Some(c)))
            .copied()
    }

    /// Tokens up to the end, or to the `)` that closes a substitution.
    fn tokens(&mut self, inside: bool) -> Res<Vec<Tok>> {
        let mut out: Vec<Tok> = Vec::new();
        let mut parens = 0usize;
        // Here-documents waiting for the end of the line: (end word, tabs
        // stripped, taken as written).
        let mut heredocs: Vec<(String, bool, bool)> = Vec::new();
        let mut want_end: Option<bool> = None;
        while let Some(c) = self.at(0) {
            let line = self.line;
            if c == '\\' && self.at(1) == Some('\n') {
                self.next();
                self.next();
                continue;
            }
            if c == '\n' {
                self.next();
                out.push(Tok {
                    kind: Kind::Newline,
                    line,
                });
                for (end, strip, quoted) in heredocs.drain(..) {
                    self.heredoc(&end, strip, quoted)?;
                }
                continue;
            }
            if c.is_whitespace() {
                self.next();
                continue;
            }
            if c == '#' {
                while self.at(0).is_some_and(|c| c != '\n') {
                    self.next();
                }
                continue;
            }
            let process = matches!(c, '<' | '>') && self.at(1) == Some('(');
            if !process && let Some(op) = self.op() {
                if op == ")" && inside && parens == 0 {
                    if !heredocs.is_empty() {
                        return Err("a here-document that doesn't end".into());
                    }
                    return Ok(out);
                }
                match op {
                    "(" => parens += 1,
                    ")" => parens = parens.saturating_sub(1),
                    "<<" => want_end = Some(false),
                    "<<-" => want_end = Some(true),
                    _ => {}
                }
                self.i += op.len();
                out.push(Tok {
                    kind: Kind::Op(op),
                    line,
                });
                continue;
            }
            let w = self.word()?;
            if let Some(strip) = want_end.take() {
                let end = w
                    .literal()
                    .ok_or("a here-document with an unclear end".to_string())?;
                let quoted = w.raw.contains(['\'', '"', '\\']);
                heredocs.push((end, strip, quoted));
            }
            // `2>`: the number belongs to the redirection.
            let fd = !w.raw.is_empty()
                && w.raw.chars().all(|c| c.is_ascii_digit())
                && matches!(self.at(0), Some('<' | '>'));
            if !fd {
                out.push(Tok {
                    kind: Kind::Word(w),
                    line,
                });
            }
        }
        if inside {
            return Err("a substitution that doesn't end".into());
        }
        if !heredocs.is_empty() {
            return Err("a here-document that doesn't end".into());
        }
        Ok(out)
    }

    fn heredoc(&mut self, end: &str, strip: bool, quoted: bool) -> Res<()> {
        loop {
            if self.at(0).is_none() {
                return Err("a here-document that doesn't end".into());
            }
            let mut l = String::new();
            while let Some(c) = self.next() {
                if c == '\n' {
                    break;
                }
                l.push(c);
            }
            let text = if strip {
                l.trim_start_matches('\t')
            } else {
                &l
            };
            if text == end {
                return Ok(());
            }
            if !quoted && (l.contains("$(") || l.contains('`') || l.contains("@P}")) {
                return Err("a here-document that runs commands".into());
            }
        }
    }

    fn word(&mut self) -> Res<Word> {
        let mut w = Word::default();
        let from = self.i;
        while let Some(c) = self.at(0) {
            match c {
                '\\' => {
                    self.next();
                    match self.next() {
                        Some('\n') | None => {}
                        Some(c) => w.push(c),
                    }
                }
                '\'' => {
                    self.next();
                    w.parts.push(Part::Lit(String::new()));
                    loop {
                        match self.next() {
                            Some('\'') => break,
                            Some(c) => w.push(c),
                            None => return Err("a quote that doesn't end".into()),
                        }
                    }
                }
                '"' => {
                    self.next();
                    w.parts.push(Part::Lit(String::new()));
                    loop {
                        match self.at(0) {
                            Some('"') => {
                                self.next();
                                break;
                            }
                            Some('\\') => {
                                self.next();
                                match self.next() {
                                    Some('\n') => {}
                                    Some(c @ ('$' | '`' | '"' | '\\')) => w.push(c),
                                    Some(c) => {
                                        w.push('\\');
                                        w.push(c);
                                    }
                                    None => return Err("a quote that doesn't end".into()),
                                }
                            }
                            Some('$') => self.dollar(&mut w, true)?,
                            Some('`') => self.backquote(&mut w)?,
                            Some(c) => {
                                self.next();
                                w.push(c);
                            }
                            None => return Err("a quote that doesn't end".into()),
                        }
                    }
                }
                '$' => self.dollar(&mut w, false)?,
                '`' => self.backquote(&mut w)?,
                '<' | '>' if self.at(1) == Some('(') => {
                    self.next();
                    self.next();
                    self.nested()?;
                    w.parts.push(Part::Any);
                }
                '*' | '?' => {
                    self.next();
                    w.parts.push(Part::Glob);
                }
                '[' => {
                    self.next();
                    // `[` and `[[` alone are commands.
                    let alone = |n: usize| self.at(n).is_none_or(char::is_whitespace);
                    let start = self.i - 1 == from;
                    if start && alone(0) {
                        w.push('[');
                    } else if start && self.at(0) == Some('[') && alone(1) {
                        self.next();
                        w.push('[');
                        w.push('[');
                    } else {
                        w.parts.push(Part::Glob);
                    }
                }
                '~' if self.i == from => {
                    self.next();
                    w.parts.push(Part::Any);
                }
                '{' => {
                    let inner: String = self.c[self.i..]
                        .iter()
                        .take_while(|c| !c.is_whitespace() && **c != '}')
                        .collect();
                    self.next();
                    if inner.contains(',') || inner.contains("..") {
                        w.parts.push(Part::Any);
                    } else {
                        w.push('{');
                    }
                }
                c if c.is_whitespace() || ";&|<>()".contains(c) => break,
                c => {
                    self.next();
                    w.push(c);
                }
            }
        }
        w.raw = self.c[from..self.i].iter().collect();
        Ok(w)
    }

    /// Reads the commands of a `$(…)`; the opening is already taken.
    fn nested(&mut self) -> Res<Vec<Tok>> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("substitutions too deep to follow".into());
        }
        let t = self.tokens(true)?;
        self.next(); // the `)`
        self.depth -= 1;
        self.subs.push(t.clone());
        Ok(t)
    }

    fn backquote(&mut self, w: &mut Word) -> Res<()> {
        self.next();
        let line = self.line;
        let mut inner = String::new();
        loop {
            match self.next() {
                Some('`') => break,
                Some('\\') => match self.next() {
                    Some(c @ ('`' | '\\' | '$')) => inner.push(c),
                    Some(c) => {
                        inner.push('\\');
                        inner.push(c);
                    }
                    None => return Err("a quote that doesn't end".into()),
                },
                Some(c) => inner.push(c),
                None => return Err("a quote that doesn't end".into()),
            }
        }
        if self.depth + 1 > MAX_DEPTH {
            return Err("substitutions too deep to follow".into());
        }
        let mut l = Lexer::new(&inner, line, self.depth + 1);
        let t = l.tokens(false)?;
        self.subs.append(&mut l.subs);
        self.changed.append(&mut l.changed);
        self.subs.push(t);
        w.parts.push(Part::Any);
        Ok(())
    }

    fn dollar(&mut self, w: &mut Word, quoted: bool) -> Res<()> {
        self.next();
        let name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
        match self.at(0) {
            Some('(') if self.at(1) == Some('(') => {
                // Arithmetic: a number, if it runs nothing.
                let mut depth = 0i32;
                let mut inner = String::new();
                while let Some(c) = self.next() {
                    match c {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        _ => {}
                    }
                    inner.push(c);
                    if depth == 0 {
                        break;
                    }
                }
                if depth != 0 || inner.contains("$(") || inner.contains(['`', '[', '=']) {
                    return Err("arithmetic it can't follow".into());
                }
                w.parts.push(Part::Any);
            }
            Some('(') => {
                self.next();
                let t = self.nested()?;
                let base = matches!(t.first().map(|t| &t.kind), Some(Kind::Word(w)) if w.raw == "basename")
                    && t.iter().all(|t| matches!(t.kind, Kind::Word(_)));
                w.parts.push(if base && quoted {
                    Part::Glob
                } else {
                    Part::Any
                });
            }
            Some('{') => {
                self.next();
                let mut inner = String::new();
                let mut depth = 1;
                loop {
                    let c = self
                        .next()
                        .ok_or("a variable that doesn't end".to_string())?;
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                    inner.push(c);
                }
                if inner.contains("$(") || inner.contains('`') || inner.ends_with("@P") {
                    return Err("a variable that runs commands".into());
                }
                let name = inner.strip_suffix(":-").unwrap_or(&inner);
                let plain = !name.is_empty()
                    && name.chars().all(name_char)
                    && !name.starts_with(|c: char| c.is_ascii_digit());
                if plain && (name == inner || name == "DPKG_ROOT") {
                    w.parts.push(Part::Var {
                        name: name.into(),
                        quoted,
                    });
                } else {
                    if inner.contains('=') {
                        self.changed
                            .push(inner.chars().take_while(|c| name_char(*c)).collect());
                    }
                    w.parts.push(Part::Any);
                }
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let mut name = String::new();
                while let Some(c) = self.at(0).filter(|c| name_char(*c)) {
                    name.push(c);
                    self.next();
                }
                w.parts.push(Part::Var { name, quoted });
            }
            Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(c) => {
                self.next();
                w.parts.push(Part::Any);
            }
            Some('\'') if !quoted => {
                self.next();
                loop {
                    match self.next() {
                        Some('\\') => {
                            self.next();
                        }
                        Some('\'') => break,
                        Some(_) => {}
                        None => return Err("a quote that doesn't end".into()),
                    }
                }
                w.parts.push(Part::Any);
            }
            Some('"') if !quoted => {}
            _ => w.push('$'),
        }
        Ok(())
    }
}

/// Where in the script something is: the blocks (`if`, `for`, `{}`…) around
/// it, and its place in the order it's written.
#[derive(Debug, Clone, Default)]
struct Place {
    blocks: Vec<usize>,
    order: usize,
}

impl Place {
    /// Whatever is at `later` runs only after this did: this is written
    /// first, and in a block around it.
    fn always_before(&self, later: &Place) -> bool {
        self.order < later.order && later.blocks.starts_with(&self.blocks)
    }
}

/// A variable given a value.
#[derive(Debug, Clone)]
struct Assigned {
    /// `None`: something unknown.
    value: Option<Word>,
    place: Place,
    /// It may not happen, or not last (`a && X=1`, `X=1 command`).
    maybe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    If,
    Loop,
    Case,
    Brace,
    Paren,
}

/// One command: its words, and the files its output goes to.
#[derive(Debug, Clone, Default)]
struct Cmd {
    line: usize,
    end: usize,
    words: Vec<Word>,
    writes: Vec<Word>,
    place: Place,
    /// Reached only through a `&&`, `||` or `|`.
    joined: bool,
    assigned: Vec<(String, Option<Word>)>,
}

/// A script that was read.
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    cmds: Vec<Cmd>,
    vars: BTreeMap<String, Vec<Assigned>>,
    functions: BTreeSet<String>,
    /// Counters for blocks and order.
    blocks: usize,
    order: usize,
}

fn assignment(w: &Word) -> Option<(String, Option<Word>)> {
    let n = w
        .raw
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
    let name = &w.raw[..n];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let rest = &w.raw[n..];
    if rest.starts_with("+=") || (rest.starts_with('[') && rest.contains("]=")) {
        return Some((name.into(), None));
    }
    if !rest.starts_with('=') {
        return None;
    }
    let mut v = w.clone();
    match v.parts.first_mut() {
        Some(Part::Lit(s)) => *s = s.get(n + 1..)?.to_string(),
        _ => return None,
    }
    // An assignment's value is never split into words.
    for p in &mut v.parts {
        if let Part::Var { quoted, .. } = p {
            *quoted = true;
        }
    }
    Some((name.into(), Some(v)))
}

impl Parsed {
    pub fn read(text: &str) -> Result<Parsed, String> {
        let mut l = Lexer::new(text, 1, 0);
        let top = l.tokens(false)?;
        let mut p = Parsed::default();
        for t in &l.subs {
            // A block of its own: what it sets doesn't last.
            let id = p.block();
            p.commands(t, vec![(Block::Paren, id)])?;
        }
        p.commands(&top, Vec::new())?;
        for name in l.changed {
            p.set(&name, None, &Place::default(), true);
        }
        Ok(p)
    }

    fn block(&mut self) -> usize {
        self.blocks += 1;
        self.blocks
    }

    fn set(&mut self, name: &str, value: Option<Word>, place: &Place, maybe: bool) {
        self.vars
            .entry(name.to_string())
            .or_default()
            .push(Assigned {
                value,
                place: place.clone(),
                maybe,
            });
    }

    fn place(&mut self, open: &[(Block, usize)]) -> Place {
        self.order += 1;
        Place {
            blocks: open.iter().map(|b| b.1).collect(),
            order: self.order,
        }
    }

    fn commands(&mut self, toks: &[Tok], mut open: Vec<(Block, usize)>) -> Res<()> {
        let astray = || "blocks it can't follow".to_string();
        let around = open.len();
        let mut i = 0;
        let mut joined = false;
        let mut cur = Cmd::default();
        let mut pattern = false;
        while i < toks.len() {
            let t = &toks[i];
            let first = cur.words.is_empty();
            if pattern {
                // `a|b)` or `esac`.
                match &t.kind {
                    Kind::Newline => i += 1,
                    Kind::Word(w) if w.raw == "esac" => {
                        open.pop();
                        pattern = false;
                        i += 1;
                    }
                    _ => {
                        if matches!(t.kind, Kind::Op("(")) {
                            i += 1;
                        }
                        while i < toks.len() && !matches!(toks[i].kind, Kind::Op(")")) {
                            i += 1;
                        }
                        if i == toks.len() {
                            return Err("a `case` it can't follow".into());
                        }
                        i += 1;
                        pattern = false;
                        // Each arm is a block of its own.
                        open.last_mut().ok_or_else(astray)?.1 = self.block();
                    }
                }
                continue;
            }
            match &t.kind {
                Kind::Op(op @ (">" | ">>" | ">|" | "&>" | "&>>" | "<>" | ">&" | "<&" | "<"))
                | Kind::Op(op @ ("<<" | "<<-" | "<<<")) => {
                    let Some(Kind::Word(w)) = toks.get(i + 1).map(|t| &t.kind) else {
                        return Err("a redirection it can't follow".into());
                    };
                    let copy = op.ends_with('&')
                        && (w.raw == "-" || w.raw.chars().all(|c| c.is_ascii_digit()));
                    if cur.line == 0 {
                        cur.line = t.line;
                    }
                    cur.end = t.line;
                    if !op.starts_with("<<") && !matches!(*op, "<" | "<&") && !copy {
                        cur.writes.push(w.clone());
                    }
                    i += 2;
                }
                Kind::Newline | Kind::Op(_) => {
                    // `name()`: a function.
                    if matches!(t.kind, Kind::Op("(")) && cur.words.len() == 1 {
                        if !matches!(toks.get(i + 1).map(|t| &t.kind), Some(Kind::Op(")"))) {
                            return Err("something it can't follow before a `(`".into());
                        }
                        self.functions.insert(cur.words[0].raw.clone());
                        cur = Cmd::default();
                        i += 2;
                        continue;
                    }
                    // Both sides of a `|`, and `&`, run in shells of their own.
                    cur.joined = joined || matches!(t.kind, Kind::Op("|" | "|&" | "&"));
                    self.finish(&mut cur, &open);
                    if !matches!(t.kind, Kind::Newline) || !joined {
                        joined = matches!(t.kind, Kind::Op("&&" | "||" | "|" | "|&"));
                    }
                    match t.kind {
                        Kind::Op(";;" | ";&" | ";;&") => {
                            if open.last().map(|b| b.0) != Some(Block::Case) {
                                return Err(astray());
                            }
                            pattern = true;
                        }
                        Kind::Op("(") => {
                            let id = self.block();
                            open.push((Block::Paren, id));
                        }
                        Kind::Op(")")
                            if open.len() <= around
                                || open.pop().map(|b| b.0) != Some(Block::Paren) =>
                        {
                            return Err(astray());
                        }
                        _ => {}
                    }
                    i += 1;
                }
                Kind::Word(w) if first && cur.writes.is_empty() => {
                    let raw = w.raw.as_str();
                    let opens = match raw {
                        "if" => Some(Block::If),
                        "while" | "until" | "for" => Some(Block::Loop),
                        "case" => Some(Block::Case),
                        "{" => Some(Block::Brace),
                        _ => None,
                    };
                    let closes = match raw {
                        "fi" => Some(Block::If),
                        "done" => Some(Block::Loop),
                        "esac" => Some(Block::Case),
                        "}" => Some(Block::Brace),
                        _ => None,
                    };
                    if let Some(b) = opens {
                        let id = self.block();
                        open.push((b, id));
                    }
                    if let Some(b) = closes {
                        if open.len() <= around || open.pop().map(|o| o.0) != Some(b) {
                            return Err(astray());
                        }
                        i += 1;
                    } else if matches!(raw, "then" | "elif" | "else") {
                        let id = self.block();
                        match open.last_mut() {
                            Some((Block::If, b)) => *b = id,
                            _ => return Err(astray()),
                        }
                        i += 1;
                    } else if matches!(raw, "if" | "while" | "until" | "do" | "!" | "{") {
                        joined = false;
                        i += 1;
                    } else if raw == "case" {
                        // case WORD in
                        i += 2;
                        while matches!(toks.get(i).map(|t| &t.kind), Some(Kind::Newline)) {
                            i += 1;
                        }
                        match toks.get(i).map(|t| &t.kind) {
                            Some(Kind::Word(w)) if w.raw == "in" => i += 1,
                            _ => return Err("a `case` it can't follow".into()),
                        }
                        pattern = true;
                    } else if raw == "for" {
                        let name = match toks.get(i + 1).map(|t| &t.kind) {
                            Some(Kind::Word(w)) => w.raw.clone(),
                            _ => return Err("a `for` it can't follow".into()),
                        };
                        i += 2;
                        while matches!(toks.get(i).map(|t| &t.kind), Some(Kind::Newline)) {
                            i += 1;
                        }
                        // Set in the loop's own block; it may never run.
                        let place = self.place(&open);
                        match toks.get(i).map(|t| &t.kind) {
                            Some(Kind::Word(w)) if w.raw == "in" => {
                                i += 1;
                                while let Some(Kind::Word(w)) = toks.get(i).map(|t| &t.kind) {
                                    self.set(&name, Some(w.clone()), &place, false);
                                    i += 1;
                                }
                            }
                            _ => self.set(&name, None, &place, false),
                        }
                    } else if raw == "function" {
                        if let Some(Kind::Word(w)) = toks.get(i + 1).map(|t| &t.kind) {
                            self.functions.insert(w.raw.clone());
                        }
                        i += 2;
                    } else if raw == "[[" {
                        while i < toks.len()
                            && !matches!(&toks[i].kind, Kind::Word(w) if w.raw == "]]")
                        {
                            i += 1;
                        }
                        if i == toks.len() {
                            return Err("a `[[` that doesn't end".into());
                        }
                        i += 1;
                    } else {
                        self.word(&mut cur, w, t.line);
                        i += 1;
                    }
                }
                Kind::Word(w) => {
                    self.word(&mut cur, w, t.line);
                    i += 1;
                }
            }
        }
        cur.joined = joined;
        self.finish(&mut cur, &open);
        if pattern || open.len() != around {
            return Err(astray());
        }
        Ok(())
    }

    fn word(&mut self, cur: &mut Cmd, w: &Word, line: usize) {
        if cur.line == 0 {
            cur.line = line;
        }
        cur.end = line + w.raw.matches('\n').count();
        if cur.words.is_empty()
            && let Some((name, value)) = assignment(w)
        {
            // Changes how the commands after it are found or run.
            if risky_name(&name) {
                cur.words.push(w.clone());
            }
            cur.assigned.push((name, value));
            return;
        }
        cur.words.push(w.clone());
    }

    fn finish(&mut self, cur: &mut Cmd, open: &[(Block, usize)]) {
        let mut c = std::mem::take(cur);
        if c.words.is_empty() && c.writes.is_empty() && c.assigned.is_empty() {
            return;
        }
        c.place = self.place(open);
        // `X=1 command` sets it for that command only.
        let maybe = c.joined || !c.words.is_empty();
        for (name, value) in std::mem::take(&mut c.assigned) {
            self.set(&name, value, &c.place, maybe);
        }
        let name = c.words.first().map(|w| w.raw.as_str()).unwrap_or_default();
        for w in c.words.iter().skip(1) {
            match name {
                "export" | "readonly" | "local" => {
                    if let Some((n, v)) = assignment(w) {
                        self.set(&n, v, &c.place, c.joined);
                    }
                }
                "read" => self.set(&w.raw, None, &c.place, true),
                // Empty from here on, and anywhere to be sure.
                "unset" => self.set(&w.raw, Some(Word::default()), &c.place, true),
                _ => {}
            }
        }
        self.cmds.push(c);
    }

    // ---- values ----

    /// What a word at a place can become: every value its variables are
    /// given anywhere, and empty unless one is sure to be set by then.
    fn values(&self, w: &Word, at: &Place) -> Vec<Vec<Part>> {
        self.expand(&w.parts, at, &mut Vec::new())
    }

    fn expand(&self, parts: &[Part], at: &Place, open: &mut Vec<String>) -> Vec<Vec<Part>> {
        const MOST: usize = 64;
        let any = || vec![vec![Part::Any]];
        let mut out: Vec<Vec<Part>> = vec![Vec::new()];
        for p in parts {
            let next: Vec<Vec<Part>> = match p {
                Part::Var { name, quoted } => {
                    let Some(set) = self.vars.get(name) else {
                        // dpkg's own, empty except when installing into
                        // another root, where every path moves with it.
                        if name == "DPKG_ROOT" {
                            continue;
                        }
                        return any();
                    };
                    if open.contains(name) || open.len() > MAX_DEPTH {
                        return any();
                    }
                    open.push(name.clone());
                    let mut vals: Vec<Vec<Part>> = Vec::new();
                    if !set.iter().any(|a| !a.maybe && a.place.always_before(at)) {
                        vals.push(Vec::new());
                    }
                    for a in set {
                        match &a.value {
                            None => vals.push(vec![Part::Any]),
                            Some(w) => vals.extend(self.expand(&w.parts, &a.place, open)),
                        }
                    }
                    open.pop();
                    if !quoted
                        && vals.iter().flatten().any(
                            |p| matches!(p, Part::Lit(s) if s.contains([' ', '\t', '\n', '*', '?', '['])),
                        )
                    {
                        return any();
                    }
                    vals
                }
                p => vec![vec![p.clone()]],
            };
            let mut grown = Vec::new();
            for a in &out {
                for b in &next {
                    let mut x = a.clone();
                    for p in b {
                        match (x.last_mut(), p) {
                            (Some(Part::Lit(s)), Part::Lit(t)) => s.push_str(t),
                            _ => x.push(p.clone()),
                        }
                    }
                    if !grown.contains(&x) {
                        grown.push(x);
                    }
                }
            }
            if grown.len() > MOST {
                return any();
            }
            out = grown;
        }
        out
    }
}

fn risky_name(name: &str) -> bool {
    name == "PATH"
        || name == "IFS"
        || name == "ENV"
        || name == "SHELLOPTS"
        || name == "CDPATH"
        || name.starts_with("LD_")
        || name.starts_with("BASH")
}

/// A `chmod` that makes a file setuid by number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chmod {
    /// The path, when the script's text settles it.
    pub path: Option<String>,
    /// As written.
    pub raw: String,
    /// One fixed absolute path, no `-R`, mode exactly 4755.
    pub plain: bool,
    /// Its first and last line in the script.
    pub lines: (usize, usize),
}

fn numeric(mode: &str) -> Option<u32> {
    (!mode.is_empty() && mode.chars().all(|c| c.is_digit(8)))
        .then(|| u32::from_str_radix(mode, 8).ok())
        .flatten()
}

struct ChmodArgs<'a> {
    mode: Option<String>,
    recursive: bool,
    /// An option other than the ones that change nothing here.
    odd: bool,
    paths: Vec<&'a Word>,
}

fn chmod_args(words: &[Word]) -> ChmodArgs<'_> {
    let mut a = ChmodArgs {
        mode: None,
        recursive: false,
        odd: false,
        paths: Vec::new(),
    };
    let mut got_mode = false;
    let mut only_paths = false;
    for w in words {
        let l = w.literal();
        match l.as_deref() {
            Some("--") if !only_paths => only_paths = true,
            Some(o) if !only_paths && o.len() > 1 && o.starts_with('-') => match o {
                "--recursive" => a.recursive = true,
                "-f" | "-v" | "-c" | "--silent" | "--quiet" | "--verbose" | "--changes" => {}
                o if !o.starts_with("--") && o.contains('R') => {
                    a.recursive = true;
                    a.odd |= !o[1..].chars().all(|c| "Rfvc".contains(c));
                }
                _ => a.odd = true,
            },
            _ if !got_mode => {
                got_mode = true;
                a.mode = l;
            }
            _ => a.paths.push(w),
        }
    }
    a
}

/// A mode that takes the setuid bit off or leaves it, and lets no one else
/// write: harmless on any file.
fn harmless_mode(mode: &str) -> bool {
    if let Some(n) = numeric(mode) {
        return n & 0o7022 == 0;
    }
    mode.split(',').all(|m| {
        let Some(i) = m.find(['+', '-', '=']) else {
            return false;
        };
        let (who, what) = (&m[..i], &m[i..]);
        let owner_only = who == "u";
        who.chars().all(|c| "ugoa".contains(c))
            && what.chars().skip(1).all(|c| "rwxX".contains(c))
            && (what.starts_with('-') || owner_only || !what.contains('w'))
    })
}

fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// What the check needs to know about the package's files.
pub struct Files<'a> {
    /// Links in the package: absolute path -> target.
    pub links: &'a BTreeMap<String, String>,
    /// Every path in the package, absolute.
    pub paths: &'a BTreeSet<String>,
}

const MERGED: &[&str] = &["bin", "sbin", "lib", "lib32", "lib64", "libx32"];

/// `/lib/x` as the system has it, `/usr/lib/x`. No link of the package's is
/// followed.
pub fn merged(path: &str) -> String {
    let first = path.trim_start_matches('/').split('/').next();
    if first.is_some_and(|f| MERGED.contains(&f)) {
        format!("/usr{path}")
    } else {
        path.to_string()
    }
}

impl Files<'_> {
    /// Where a path really leads, through the package's own links and the
    /// system's (`/lib` is `/usr/lib`). `None`: can't tell.
    pub fn resolve(&self, path: &str) -> Option<String> {
        let mut todo: Vec<String> = path.split('/').rev().map(String::from).collect();
        let mut done: Vec<String> = Vec::new();
        let mut hops = 0;
        while let Some(c) = todo.pop() {
            match c.as_str() {
                "" | "." => continue,
                ".." => {
                    done.pop();
                    continue;
                }
                _ => {}
            }
            if done.is_empty() && MERGED.contains(&c.as_str()) {
                done.push("usr".into());
            }
            done.push(c);
            if done[0] == "proc" || (done[0] == "dev" && done.get(1).is_some_and(|d| d == "fd")) {
                return None;
            }
            let here = format!("/{}", done.join("/"));
            // The package may name the link by the old place.
            let link = self.links.get(&here).or_else(|| {
                here.strip_prefix("/usr")
                    .filter(|h| MERGED.contains(&h.split('/').nth(1).unwrap_or_default()))
                    .and_then(|h| self.links.get(h))
            });
            if let Some(target) = link {
                hops += 1;
                if hops > 40 {
                    return None;
                }
                done.pop();
                if target.starts_with('/') {
                    done.clear();
                }
                todo.extend(target.split('/').rev().map(String::from));
            }
        }
        Some(format!("/{}", done.join("/")))
    }

    /// Where an entry of the package ends up: its folder through every link
    /// (`resolve`), then its own name, not followed. `None`: can't tell.
    pub fn place(&self, path: &str) -> Option<String> {
        let (folder, name) = path.rsplit_once('/')?;
        let folder = self.resolve(folder)?;
        Some(merged(&format!("{}/{name}", folder.trim_end_matches('/'))))
    }

    /// Whether a word's value could be the file or a folder above it.
    /// `cwd`: relative paths start at `/` (where dpkg runs scripts).
    fn could_reach(&self, value: &[Part], file: &str, cwd: bool) -> bool {
        let mut lit = String::new();
        let mut glob = false;
        for p in value {
            match p {
                Part::Any | Part::Var { .. } => return true,
                Part::Glob => glob = true,
                Part::Lit(s) if glob => {
                    if s.split('/').any(|c| c.ends_with("..")) {
                        return true;
                    }
                }
                Part::Lit(s) => lit.push_str(s),
            }
        }
        if !glob && lit.is_empty() {
            return false;
        }
        if !lit.starts_with('/') && !cwd {
            return true;
        }
        if !glob {
            let Some(r) = self.resolve(&lit) else {
                return true;
            };
            return file == r || r == "/" || file.starts_with(&format!("{r}/"));
        }
        let (dir, stem) = lit.rsplit_once('/').unwrap_or(("", &lit));
        let Some(dir) = self.resolve(dir) else {
            return true;
        };
        let start = format!("{}/{stem}", dir.trim_end_matches('/'));
        file.starts_with(&start) || self.links.keys().any(|l| l.starts_with(&start))
    }

    /// Whether copying this could bring a file with that name along.
    fn brings(&self, value: &[Part], name: &str) -> bool {
        let mut lit = String::new();
        for (n, p) in value.iter().enumerate() {
            match p {
                Part::Lit(s) => lit.push_str(s),
                _ => {
                    let rest = value[n..]
                        .iter()
                        .any(|p| matches!(p, Part::Lit(s) if s.contains('/')));
                    let stem = lit.rsplit('/').next().unwrap_or_default();
                    return !rest && name.starts_with(stem);
                }
            }
        }
        if lit.is_empty() {
            return false;
        }
        let Some(r) = self.resolve(&lit) else {
            return true;
        };
        base(&r) == name
            || self
                .paths
                .iter()
                .any(|p| p.starts_with(&format!("{r}/")) && base(p) == name)
    }
}

/// Commands that change no file they're given, whatever their arguments.
const HARMLESS: &[&str] = &[
    ":",
    "true",
    "false",
    "echo",
    "test",
    "[",
    "type",
    "shift",
    "return",
    "exit",
    "break",
    "continue",
    "unset",
    "read",
    "cd",
    "pwd",
    "umask",
    "uname",
    "id",
    "whoami",
    "getent",
    "which",
    "readlink",
    "realpath",
    "dirname",
    "basename",
    "cat",
    "grep",
    "egrep",
    "fgrep",
    "head",
    "tail",
    "wc",
    "cut",
    "tr",
    "sleep",
    "stat",
    "ls",
    "sync",
    "mkdir",
    "rmdir",
    "lsb_release",
    "pgrep",
    "pkill",
    "kill",
    "killall",
    "logger",
    "ischroot",
    "ldconfig",
    "dpkg-query",
    "update-mime-database",
    "update-desktop-database",
    "gtk-update-icon-cache",
    "gtk-update-icon-cache-3.0",
    "update-icon-caches",
    "update-menus",
    "glib-compile-schemas",
    "xdg-mime",
    "xdg-icon-resource",
    "xdg-desktop-menu",
    "xdg-settings",
    "systemctl",
    "deb-systemd-helper",
    "deb-systemd-invoke",
    "invoke-rc.d",
    "update-rc.d",
    "service",
    "udevadm",
    "apparmor_parser",
    "apparmor_status",
    "aa-status",
    "aa-enabled",
    "adduser",
    "addgroup",
    "useradd",
    "groupadd",
];

/// Commands whose arguments are the files they change (or copy).
const WRITERS: &[&str] = &[
    "cp",
    "mv",
    "ln",
    "install",
    "touch",
    "tee",
    "truncate",
    "chown",
    "chgrp",
    "rm",
    "unlink",
    "update-alternatives",
];

/// `s/a/b/p` and nothing else: sed can also write files and run commands.
fn plain_substitution(program: &str) -> bool {
    let mut c = program.chars();
    if c.next() != Some('s') {
        return false;
    }
    let Some(d) = c.next().filter(|d| !d.is_alphanumeric() && *d != '\\') else {
        return false;
    };
    let (mut seen, mut esc) = (0, false);
    for c in c {
        if c == '\n' {
            return false;
        }
        if seen == 2 {
            if !"gpiI0123456789".contains(c) {
                return false;
            }
        } else if esc {
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == d {
            seen += 1;
        }
    }
    seen == 2
}

/// A command that only reads, for the ones where that depends on how
/// they're used. `None`: not one of these.
fn only_reads(name: &str, args: &[Word]) -> Option<bool> {
    let lits: Vec<Option<String>> = args.iter().map(Word::literal).collect();
    let has = |f: &dyn Fn(&str) -> bool| lits.iter().flatten().any(|a| f(a));
    Some(match name {
        "set" => !has(&|a| a.contains("alias")),
        "export" | "readonly" | "local" => args.iter().all(|w| {
            assignment(w).map_or_else(
                || w.raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                |(n, _)| !risky_name(&n),
            )
        }),
        "printf" | "hash" => !lits
            .first()
            .is_some_and(|a| a.as_deref().is_none_or(|a| a.starts_with('-') && a != "-r")),
        "." | "source" => {
            args.len() == 1 && lits[0].as_deref() == Some("/usr/share/debconf/confmodule")
        }
        "unshare" => lits.iter().all(|a| {
            matches!(
                a.as_deref(),
                Some("--user" | "-U" | "-r" | "--map-root-user" | "-Ur" | "true" | "/bin/true")
            )
        }),
        "dpkg" => matches!(
            lits.first().and_then(|a| a.as_deref()),
            Some("--compare-versions" | "--print-architecture" | "-s" | "--status" | "-l" | "-L")
        ),
        "find" => {
            !has(&|a| {
                ["-exec", "-ok", "-delete", "-fprint", "-fls"]
                    .iter()
                    .any(|b| a.starts_with(b))
            }) && lits.iter().enumerate().skip(1).all(|(n, a)| {
                a.is_some()
                    || matches!(
                        lits[n - 1].as_deref(),
                        Some("-user" | "-uid" | "-group" | "-gid")
                    )
            })
        }
        "sed" => {
            let options = |a: &str| a.starts_with('-');
            let mut rest = lits.iter().filter(|a| !a.as_deref().is_some_and(options));
            !has(&|a| options(a) && !matches!(a, "-n" | "-E" | "-r" | "-nE" | "-nr" | "-En"))
                && rest
                    .next()
                    .is_some_and(|p| p.as_deref().is_some_and(plain_substitution))
        }
        "awk" => {
            let mut n = 0;
            while lits.get(n).is_some_and(|a| a.as_deref() == Some("-v")) {
                n += 2;
            }
            // Only `print` can write a file or feed a command.
            lits.get(n).cloned().flatten().is_some_and(|p| {
                !p.starts_with('-')
                    && !["print", "system", "getline", "@"]
                        .iter()
                        .any(|b| p.contains(b))
            })
        }
        _ => return None,
    })
}

impl Parsed {
    fn name(&self, c: &Cmd) -> (Option<String>, usize) {
        let n = c.words.first().and_then(Word::literal);
        if n.as_deref() == Some("command") && c.words.len() > 1 {
            let asks = matches!(c.words[1].raw.as_str(), "-v" | "-V");
            return if asks {
                (Some("type".into()), 0)
            } else {
                (c.words[1].literal(), 1)
            };
        }
        (n, 0)
    }

    /// Every numeric `chmod` with the setuid bit.
    pub fn setuid_chmods(&self) -> Vec<Chmod> {
        let mut out = Vec::new();
        for c in &self.cmds {
            let (name, at) = self.name(c);
            if name.as_deref().map(base) != Some("chmod") {
                continue;
            }
            let a = chmod_args(&c.words[at + 1..]);
            let Some(mode) = a.mode.as_deref().and_then(numeric) else {
                continue;
            };
            if mode & 0o4000 == 0 {
                continue;
            }
            for w in a.paths {
                let fixed = w.literal();
                let settled = fixed.clone().or_else(|| {
                    let mut all: Vec<String> = Vec::new();
                    for v in self.values(w, &c.place) {
                        match v.as_slice() {
                            [] => {}
                            [Part::Lit(s)] => all.push(s.clone()),
                            _ => return None,
                        }
                    }
                    // Fragments left by an empty variable aside, the
                    // longest is the path meant.
                    all.into_iter().max_by_key(String::len)
                });
                out.push(Chmod {
                    plain: fixed.is_some_and(|p| p.starts_with('/'))
                        && mode == 0o4755
                        && !a.recursive
                        && !a.odd,
                    path: settled.filter(|_| !a.recursive),
                    raw: w.raw.trim_matches(['\'', '"']).to_string(),
                    lines: (c.line, c.end),
                });
            }
        }
        out
    }

    /// The first command that changes `file` or a folder above it, or that
    /// can't be followed: its line and why. `file` is resolved already.
    pub fn disturbs(&self, file: &str, removing: bool, files: &Files) -> Option<(usize, String)> {
        // dpkg runs scripts in `/`; after a `cd`, relative paths can be
        // anywhere.
        let at_root = !self
            .cmds
            .iter()
            .any(|c| c.words.first().is_some_and(|w| w.raw == "cd"));
        for c in &self.cmds {
            let reaches = |w: &Word| {
                self.values(w, &c.place)
                    .iter()
                    .any(|v| files.could_reach(v, file, at_root))
            };
            if c.writes.iter().any(|w| {
                reaches(w)
                    || self
                        .values(w, &c.place)
                        .iter()
                        .any(|v| files.brings(v, base(file)))
            }) {
                return Some((c.line, "it may write that file".into()));
            }
            if c.words.is_empty() {
                continue;
            }
            let unclear = |why: &str| Some((c.line, why.to_string()));
            let (Some(full), at) = self.name(c) else {
                return unclear("it runs something Gimbal can't follow");
            };
            if self.functions.contains(&full) || full.starts_with("db_") {
                continue;
            }
            let name = base(&full).to_string();
            if full.contains('/')
                && !matches!(
                    full.rsplit_once('/').map(|(d, _)| d),
                    Some("/bin" | "/sbin" | "/usr/bin" | "/usr/sbin")
                )
            {
                return unclear("it runs a program of its own");
            }
            // The package brings a program by that name.
            if [
                "usr/local/bin",
                "usr/local/sbin",
                "usr/bin",
                "usr/sbin",
                "bin",
                "sbin",
            ]
            .iter()
            .any(|d| files.paths.contains(&format!("/{d}/{name}")))
            {
                return unclear("it runs a program of its own");
            }
            let args = &c.words[at + 1..];
            if HARMLESS.contains(&name.as_str()) {
                continue;
            }
            if name == "." && files.paths.contains("/usr/share/debconf/confmodule") {
                return unclear("it runs a file of its own");
            }
            if let Some(ok) = only_reads(&name, args) {
                if ok {
                    continue;
                }
                return unclear("it does something Gimbal can't follow");
            }
            if name == "chmod" {
                let a = chmod_args(args);
                let Some(mode) = a.mode.as_deref() else {
                    return unclear("it changes rights in a way Gimbal can't follow");
                };
                let helper_mode = numeric(mode) == Some(0o4755) && !a.recursive;
                for w in &a.paths {
                    let itself = w
                        .literal()
                        .and_then(|p| files.resolve(&p))
                        .is_some_and(|p| p == file);
                    if harmless_mode(mode) || (helper_mode && itself) {
                        continue;
                    }
                    // A setuid chmod of something else is reported by
                    // itself; one that may be this file isn't clear.
                    if reaches(w) {
                        return unclear("it changes that file's or its folder's rights");
                    }
                }
                continue;
            }
            if WRITERS.contains(&name.as_str()) {
                if removing && name == "rm" {
                    continue;
                }
                let into = args
                    .iter()
                    .any(|w| w.raw.starts_with("-t") || w.raw.starts_with("--t"));
                for (n, w) in args.iter().enumerate() {
                    let mut w = w.clone();
                    let option = w.raw.starts_with('-');
                    if option {
                        // `--target-directory=/opt/x`, `-t/opt/x`.
                        let Some(l) = w.literal() else {
                            return unclear("it changes files Gimbal can't tell");
                        };
                        let Some(i) = l.find('/') else { continue };
                        w.parts = vec![Part::Lit(l[i..].to_string())];
                    }
                    if name == "update-alternatives"
                        && w.literal().is_some_and(|l| !l.starts_with('/'))
                    {
                        continue;
                    }
                    if reaches(&w) {
                        return unclear(if w.literal().is_some() {
                            "it changes that file or its folder"
                        } else {
                            "it may change that file"
                        });
                    }
                    // Where it goes takes its name from what's copied.
                    let goes = n + 1 == args.len() && !into;
                    if matches!(name.as_str(), "cp" | "mv" | "ln" | "install")
                        && self.values(&w, &c.place).iter().any(|v| {
                            !(goes && v.contains(&Part::Glob)) && files.brings(v, base(file))
                        })
                    {
                        return unclear("it may put another file in its place");
                    }
                }
                // A link's text is read from the link's own folder.
                if name == "ln" && self.link_reaches(args, &c.place, file, files) {
                    return unclear("it makes a link to its folder");
                }
                continue;
            }
            return unclear("it runs something Gimbal can't follow");
        }
        None
    }

    fn link_reaches(&self, args: &[Word], at: &Place, file: &str, files: &Files) -> bool {
        let words: Vec<&Word> = args.iter().filter(|w| !w.raw.starts_with('-')).collect();
        let Some((dest, targets)) = words.split_last() else {
            return false;
        };
        let lits = |w: &Word| -> Vec<Option<String>> {
            self.values(w, at)
                .into_iter()
                .map(|v| match v.as_slice() {
                    [] => Some(String::new()),
                    [Part::Lit(s)] => Some(s.clone()),
                    _ => None,
                })
                .collect()
        };
        for t in targets {
            for t in lits(t) {
                // Not settled, but `reaches` has judged absolute ones.
                let Some(t) = t else { continue };
                if t.starts_with('/') || t.is_empty() {
                    continue;
                }
                for d in lits(dest) {
                    let Some(d) = d else { return true };
                    if d.is_empty() {
                        continue;
                    }
                    let folder = d.rsplit_once('/').map_or("", |(f, _)| f);
                    for from in [folder, d.as_str()] {
                        let v = [Part::Lit(format!("/{from}/{t}"))];
                        if files.could_reach(&v, file, true) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}
