//! The dictionary: words, defining them, finding them, SEE and WORDS.

use crate::*;
use std::fmt::Write as _;

pub(crate) const FORTH_WID: usize = 1; // word list ids count from 1
pub(crate) const MAX_ORDER: usize = 16; // word lists in the search order

/// A MODULE being defined: the search order and the word list for
/// definitions from before it, to come back to at END-MODULE.
pub(crate) struct ModuleFrame {
    pub(crate) order: Vec<usize>,
    pub(crate) current_wid: usize,
    pub(crate) public: usize,
    pub(crate) exported: bool,
}

#[derive(Clone)]
pub(crate) enum Kind {
    Prim(Prim),
    Host(Rc<HostWord>), // a word added through the host API (host.rs)
    Colon(Rc<Vec<Instr>>),
    Constant(Cell),
    Created {
        addr: Cell,
        does: Option<(Rc<Vec<Instr>>, usize)>,
    },
    Value(usize),    // address of the value's cell
    TwoValue(usize), // address of a 2VALUE's two cells, laid out as by 2!
    FValue(usize),   // address of an FVALUE's float
    Defer(usize),    // address of the cell holding the xt to run
    Marker {
        dict_len: usize, // dictionary length before the marker, itself included
        here: usize,
        wordlists: usize,
        order: Vec<usize>,
        current_wid: usize,
    },
}

pub(crate) struct Word {
    pub(crate) name: String,
    pub(crate) kind: Kind,
    pub(crate) immediate: bool,
    pub(crate) compile_only: bool, // throws -14 outside a definition
    pub(crate) hidden: bool,
    pub(crate) wid: usize,                       // the word list it is in
    pub(crate) here: usize,                      // HERE when it was defined, for FORGET
    pub(crate) name_addr: Option<usize>,         // its name on the heap, once NAME>STRING asked
    pub(crate) size: usize, // what it takes outside Forth memory (Limits::space)
    pub(crate) origin: Option<(Rc<str>, usize)>, // where the program defined it: source and line, for WHERE
    pub(crate) effect: Option<Rc<str>>, // the stack-effect comment after its name, for HELP
}

/// The words an empty search order still finds.
pub(crate) const ROOT_WORDS: [&str; 6] =
    ["FORTH", "FORTH-WORDLIST", "GET-ORDER", "ONLY", "ORDER", "SET-ORDER"];

impl Forth {
    pub(crate) fn define(&mut self, name: &str, kind: Kind) -> usize {
        let size = WORD_SPACE + name.len();
        let origin = if self.fence > 0 {
            let (source, line, ..) = self.place(self.first_line);
            Some((Rc::from(source), line))
        } else {
            None
        };
        self.space += size;
        let name = name.to_ascii_uppercase();
        self.index.entry(name.clone()).or_default().push(self.dict.len());
        self.dict.push(Word {
            name,
            kind,
            immediate: false,
            compile_only: false,
            hidden: false,
            wid: self.current_wid,
            here: self.here,
            name_addr: None,
            size,
            origin,
            effect: None,
        });
        self.dict.len() - 1
    }

    /// Defines a word of the program: as `define`, but within the space
    /// limit of the sandbox.
    pub(crate) fn new_word(&mut self, name: &str, kind: Kind) -> Res<usize> {
        let xt = self.define(name, kind);
        if let Err(e) = self.check_space() {
            self.forget_from(xt);
            return Err(e);
        }
        Ok(xt)
    }

    /// Adds the code of a colon definition to its size, within the space
    /// limit.
    pub(crate) fn count_code(&mut self, xt: usize, instructions: usize) -> Res {
        let size = instructions * INSTR_SPACE;
        self.dict[xt].size += size;
        self.space += size;
        self.check_space()
    }

    pub(crate) fn prim(&mut self, name: &str, f: Prim) {
        self.define(name, Kind::Prim(f));
    }

    pub(crate) fn imm(&mut self, name: &str, f: Prim) {
        let xt = self.define(name, Kind::Prim(f));
        self.dict[xt].immediate = true;
    }

    /// A primitive that may only run while a definition is being compiled.
    pub(crate) fn compile_prim(&mut self, name: &str, f: Prim) {
        let xt = self.define(name, Kind::Prim(f));
        self.dict[xt].compile_only = true;
    }

    /// An immediate primitive that may only run while a definition is being compiled.
    pub(crate) fn compile_imm(&mut self, name: &str, f: Prim) {
        self.compile_prim(name, f);
        self.dict.last_mut().unwrap().immediate = true;
    }

    pub(crate) fn variable(&mut self, name: &str, addr: usize) {
        self.define(name, Kind::Created { addr: to_cell(addr), does: None });
    }

    /// Deletes the words from index `len` on, for MARKER and FORGET.
    pub(crate) fn forget_from(&mut self, len: usize) {
        self.invalidate_native();
        for w in self.dict.drain(len..) {
            // The forgotten words are the newest of their name, so each one takes the last xt.
            if let Some(xts) = self.index.get_mut(&w.name) {
                xts.pop();
                if xts.is_empty() {
                    self.index.remove(&w.name);
                }
            }
            self.space -= w.size;
            if let Some(a) = w.name_addr {
                self.heap.free(a);
            }
        }
    }

    /// Looks a word up in the search order. An empty search order still
    /// finds the words of `ROOT_WORDS`, so the system stays usable.
    pub(crate) fn find(&self, name: &str) -> Option<usize> {
        Self::with_upper(name, |upper| {
            if self.order.is_empty() {
                if !ROOT_WORDS.contains(&upper) {
                    return None;
                }
                return self.find_upper(upper, |wid| wid == FORTH_WID);
            }
            self.order.iter().find_map(|&wid| self.find_upper(upper, |w| w == wid))
        })
    }

    /// Looks a word up in one word list.
    pub(crate) fn find_in(&self, name: &str, wid: usize) -> Option<usize> {
        Self::with_upper(name, |upper| self.find_upper(upper, |w| w == wid))
    }

    /// The newest visible word with this upper-case name in a word list
    /// that `wanted` accepts.
    fn find_upper(&self, upper: &str, wanted: impl Fn(usize) -> bool) -> Option<usize> {
        let xts = self.index.get(upper)?;
        xts.iter().rev().copied().find(|&xt| {
            let w = &self.dict[xt];
            !w.hidden && wanted(w.wid)
        })
    }

    /// Runs `f` with `name` in upper case, without allocating for the
    /// usual short names.
    fn with_upper<T>(name: &str, f: impl FnOnce(&str) -> T) -> T {
        let mut buf = [0u8; 64];
        let bytes = name.as_bytes();
        if bytes.len() <= buf.len() {
            let buf = &mut buf[..bytes.len()];
            buf.copy_from_slice(bytes);
            buf.make_ascii_uppercase();
            // Upper-casing ASCII letters leaves valid UTF-8 valid.
            if let Ok(upper) = std::str::from_utf8(buf) {
                return f(upper);
            }
        }
        f(&name.to_ascii_uppercase())
    }

    pub(crate) fn find_or_err(&self, name: &str) -> Res<usize> {
        self.find(name).ok_or_else(|| self.undefined(name))
    }

    /// -13 for a name that is not in the search order; when a word list
    /// with a name has it, the hint says which, and how to search it.
    pub(crate) fn undefined(&self, name: &str) -> Throw {
        let mut e = Throw::with(UNDEFINED_WORD, name);
        let upper = name.to_ascii_uppercase();
        let named = |wid: usize| self.wordlists.get(wid.checked_sub(1)?)?.as_deref();
        let elsewhere = self.dict.iter().rev().find_map(|w| {
            let other = w.hidden || w.name != upper || self.order.contains(&w.wid);
            if other { None } else { named(w.wid) }
        });
        if let Some(list) = elsewhere {
            // ALSO needs a word list in the search order to copy.
            let fix = match (self.order.is_empty(), list) {
                (true, "FORTH") => "ONLY FORTH".to_string(),
                (true, _) => format!("ONLY FORTH ALSO {list}"),
                (false, _) => format!("ALSO {list}"),
            };
            e.hint = Some(format!("it is in the word list {list}; {fix} finds it"));
        } else {
            let close = self.close_names(&upper);
            if let Some(first) = close.first() {
                let shown = close.iter().take(3).map(String::as_str).collect::<Vec<_>>().join(" ");
                e.hint = Some(format!("did you mean {shown}? HELP {first} shows what it does"));
            }
        }
        e
    }

    pub(crate) fn show(&self, instr: &Instr) -> String {
        match instr {
            Instr::Call(xt) => self.dict[*xt].name.clone(),
            Instr::Lit(n) => n.to_string(),
            Instr::Branch(t) => format!("BRANCH {t}"),
            Instr::ZBranch(t) => format!("0BRANCH {t}"),
            Instr::Of(t) => format!("(OF) {t}"),
            Instr::Drop => "DROP".into(),
            Instr::Do(t) => format!("(DO) {t}"),
            Instr::QDo(t) => format!("(?DO) {t}"),
            Instr::Loop(t) => format!("(LOOP) {t}"),
            Instr::PlusLoop(t) => format!("(+LOOP) {t}"),
            Instr::Leave => "LEAVE".into(),
            Instr::Print(s) => format!(".\" {}\"", String::from_utf8_lossy(s)),
            Instr::Abort(s) => format!("ABORT\" {}\"", String::from_utf8_lossy(s)),
            Instr::Compile(xt) => format!("POSTPONE {}", self.dict[*xt].name),
            Instr::SetDoes(_) => "DOES>".into(),
            Instr::Store(addr) => format!("{addr} !"),
            Instr::Fetch(addr) => format!("{addr} @"),
            Instr::FLit(r) => format!("{r:E}"),
            Instr::FStore(addr) => format!("{addr} F!"),
            Instr::Locals(at, take, zeroed) => format!("(LOCALS) {at} {take} {zeroed}"),
            Instr::Local(i) => format!("LOCAL#{i}"),
            Instr::ToLocal(i) => format!("TO LOCAL#{i}"),
            Instr::Exit => "EXIT".into(),
        }
    }

    pub(crate) fn see(&mut self) -> Res {
        let name = self.name()?;
        let w = &self.dict[self.find_or_err(&name)?];
        let mut text = match &w.kind {
            Kind::Prim(_) if w.compile_only => format!("{} is a compile-only primitive", w.name),
            Kind::Prim(_) => format!("{} is a primitive", w.name),
            Kind::Host(_) => format!("{} is a host word", w.name),
            Kind::Constant(v) => format!("{v} CONSTANT {}", w.name),
            Kind::Created { addr, does } => format!(
                "CREATE {} ( address {addr} ){}",
                w.name,
                if does.is_some() { " with DOES>" } else { "" }
            ),
            Kind::Colon(code) => {
                let mut s = format!(": {}\n", w.name);
                for (i, instr) in code.iter().enumerate() {
                    let _ = writeln!(s, "{i:>4}  {}", self.show(instr));
                }
                s + ";"
            }
            Kind::Value(addr) => format!("{} VALUE {}", self.get(*addr), w.name),
            Kind::FValue(addr) => format!("{:E} FVALUE {}", self.fget(*addr), w.name),
            Kind::TwoValue(addr) => {
                format!("{} {} 2VALUE {}", self.get(*addr + CELL), self.get(*addr), w.name)
            }
            Kind::Defer(addr) => match self.dict.get(to_index(self.get(*addr))) {
                Some(action) => format!("DEFER {} IS {}", w.name, action.name),
                None => format!("DEFER {}", w.name),
            },
            Kind::Marker { .. } => format!("MARKER {}", w.name),
        };
        if w.immediate {
            text += " IMMEDIATE";
        }
        text.push('\n');
        self.emit_str(&text);
        Ok(())
    }

    /// WORDS: the words of the first word list in the search order.
    pub(crate) fn words(&mut self) {
        let mut seen = HashSet::new();
        let mut text = String::new();
        let mut line = String::new();
        let first = self.order.first().copied();
        for w in self.dict.iter().rev() {
            if w.hidden || Some(w.wid) != first || !seen.insert(w.name.as_str()) {
                continue;
            }
            if line.len() + w.name.len() > 72 {
                text += line.trim_end();
                text.push('\n');
                line.clear();
            }
            line += &w.name;
            line.push(' ');
        }
        text += line.trim_end();
        text.push('\n');
        self.emit_str(&text);
    }
}
