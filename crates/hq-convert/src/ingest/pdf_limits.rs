//! Limits for PDFs that nest or repeat without end.
//!
//! `hayro` reads arrays and dictionaries by calling itself, and runs a drawing as often as the
//! page asks. A few kilobytes can then use up the stack, which ends the whole program, or draw one
//! line of text a billion times. These checks run first and need little memory themselves.

use std::collections::HashMap;
use std::io::Read;

use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::hayro_syntax::content::UntypedIter;
use hayro_interpret::hayro_syntax::object::dict::keys::{
    CONTENTS, DESCENDANT_FONTS, RESOURCES, SUBTYPE, W, W2,
};
use hayro_interpret::hayro_syntax::object::{Array, Dict, Name, Object, ObjectIdentifier, Stream};
use hayro_interpret::hayro_syntax::page::{Page, Resources};

/// Most lists or dictionaries open at once. Real files stay below a hundred, but packed bytes are
/// counted too, and in a large file those can look like a few thousand by chance.
const MAX_OPEN: usize = 10_000;
/// Most bytes one packed stream may hold, pictures aside.
const MAX_UNPACKED: u64 = 256 << 20;
/// Most drawing states kept open at once: each one takes the reader about 600 bytes.
const MAX_SAVED: usize = 10_000;
/// Most bytes one piece of text may hold. The reader sets out all of its letters, at about 200
/// bytes each, before it hands over the first.
const MAX_TEXT: usize = 1 << 20;
/// Most letter widths written out for one font, which can have 65,536 letters.
const MAX_WIDTHS: u64 = 1_000_000;
/// What running one drawing costs on top of its length, in bytes.
const RUN_COST: u64 = 500;

/// Counts how deep `[` and `<<` nest.
#[derive(Default)]
struct Nesting {
    open: usize,
    before: u8,
}

impl Nesting {
    /// Whether it stays below the limit.
    fn holds(&mut self, bytes: &[u8]) -> bool {
        for &byte in bytes {
            let pair = std::mem::replace(&mut self.before, byte) == byte;
            match byte {
                b'[' => self.open += 1,
                b'<' if pair => (self.open, self.before) = (self.open + 1, 0),
                b']' => self.open = self.open.saturating_sub(1),
                b'>' if pair => (self.open, self.before) = (self.open.saturating_sub(1), 0),
                _ => {}
            }
            if self.open > MAX_OPEN {
                return false;
            }
        }
        true
    }
}

/// Whether the file, and what is packed inside it, nests and unpacks within reason.
pub fn is_sound(bytes: &[u8]) -> bool {
    if !Nesting::default().holds(bytes) {
        return false;
    }
    let finder = memchr::memmem::Finder::new(b"stream");
    let mut from = 0;
    while let Some(found) = finder.find(&bytes[from..]) {
        let at = from + found;
        from = at + b"stream".len();
        if bytes[..at].ends_with(b"end") {
            continue;
        }
        // The dictionary sits right before it. A picture is not read for its text.
        let near = &bytes[at.saturating_sub(2_000)..at];
        let dict = memchr::memmem::rfind(near, b" obj").map_or(near, |obj| &near[obj..]);
        let body = bytes[from..].trim_ascii_start();
        if memchr::memmem::find(dict, b"/Image").is_none() && !unpacks_well(body) {
            return false;
        }
    }
    true
}

/// Unpacks a piece at a time and keeps nothing. What is not packed this way passes.
fn unpacks_well(body: &[u8]) -> bool {
    let mut unpacked = flate2::read::ZlibDecoder::new(body).take(MAX_UNPACKED + 1);
    let (mut nesting, mut piece) = (Nesting::default(), [0u8; 16 * 1024]);
    while let Ok(n) = unpacked.read(&mut piece) {
        if n == 0 {
            break;
        }
        if !nesting.holds(&piece[..n]) {
            return false;
        }
    }
    unpacked.limit() > 0
}

/// Whether the letter widths of every font are for a number of letters a font can have. The reader
/// writes out each range in full, and a damaged one can hold four billion.
pub fn has_sound_fonts(pdf: &Pdf) -> bool {
    pdf.objects().into_iter().all(|object| {
        let Object::Dict(dict) = object else {
            return true;
        };
        let inner = dict.get::<Array<'_>>(DESCENDANT_FONTS);
        let mut inner = inner.iter().flat_map(Array::iter::<Dict<'_>>);
        has_sound_widths(&dict) && inner.all(|font| has_sound_widths(&font))
    })
}

fn has_sound_widths(font: &Dict<'_>) -> bool {
    let mut letters = 0u64;
    let mut add = |first: u32, last: u32| {
        letters += u64::from(last.saturating_sub(first)) + 1;
        letters <= MAX_WIDTHS
    };
    // Either a first letter and a list, or the first and last letter that share what follows.
    if let Some(widths) = font.get::<Array<'_>>(W) {
        let mut widths = widths.flex_iter();
        loop {
            if widths.next::<(u32, Array<'_>)>().is_some() {
                continue;
            }
            match widths.next::<(u32, u32, f32)>() {
                Some((first, last, _)) if !add(first, last) => return false,
                Some(_) => {}
                None => break,
            }
        }
    }
    if let Some(widths) = font.get::<Array<'_>>(W2) {
        let mut widths = widths.flex_iter();
        loop {
            if widths.next::<(u32, Array<'_>)>().is_some() {
                continue;
            }
            match widths.next::<(u32, u32, f32, f32, f32)>() {
                Some((first, last, ..)) if !add(first, last) => return false,
                Some(_) => {}
                None => break,
            }
        }
    }
    true
}

/// How much work the pages of one file are, in bytes of drawing to run.
#[derive(Default)]
pub struct Work {
    /// How long the parts of pages are, unpacked.
    sizes: HashMap<ObjectIdentifier, u64>,
    /// Drawings already added up. `None` while one is being added up: it draws itself.
    known: HashMap<(ObjectIdentifier, Option<Names>), Option<u64>>,
    pages: usize,
}

/// Whose list of names is in force. What a name stands for is not the same in another list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Names {
    Page(usize),
    Drawing(ObjectIdentifier),
}

impl Work {
    /// The work of one page with every drawing it runs, or `None` when that is more than `most`.
    pub fn of_page(&mut self, page: &Page<'_>, most: u64) -> Option<u64> {
        // Many pages can share one long stream, and a page can list it any number of times. The
        // page puts them all together and keeps them, so they are added up first.
        let contents = page.raw();
        let listed = contents.get::<Array<'_>>(CONTENTS);
        let listed = listed.iter().flat_map(Array::iter::<Stream<'_>>);
        let mut size = 0;
        for part in contents
            .get::<Stream<'_>>(CONTENTS)
            .into_iter()
            .chain(listed)
        {
            size += *self
                .sizes
                .entry(part.obj_id())
                .or_insert_with(|| part.decoded().map_or(0, |d| d.len() as u64));
            if size > most {
                return None;
            }
        }
        let content = page.page_stream().unwrap_or_default();
        if !Nesting::default().holds(content) {
            return None;
        }
        self.pages += 1;
        self.of(content, page.resources(), Names::Page(self.pages), 0)
            .filter(|work| *work <= most)
    }

    fn of(
        &mut self,
        content: &[u8],
        resources: &Resources<'_>,
        names: Names,
        depth: u32,
    ) -> Option<u64> {
        let mut total = RUN_COST + content.len() as u64;
        let named = !resources.x_objects.is_empty();
        let mut saved = 0usize;
        let mut steps = UntypedIter::new(content);
        while let Some(step) = steps.next() {
            match &**step.operator {
                b"q" => saved += 1,
                b"Q" => saved = saved.saturating_sub(1),
                b"Tj" | b"TJ" | b"'" | b"\""
                    if content.len() > MAX_TEXT
                        && step.operands().map(text_len).sum::<usize>() > MAX_TEXT =>
                {
                    return None;
                }
                _ => {}
            }
            if saved > MAX_SAVED {
                return None;
            }
            // `hayro` goes 50 deep.
            if **step.operator != *b"Do" || !named || depth > 50 {
                continue;
            }
            let Some(Object::Name(name)) = step.operands().next() else {
                continue;
            };
            total = total.saturating_add(self.of_drawing(name, resources, names, depth)?);
        }
        Some(total)
    }

    fn of_drawing(
        &mut self,
        name: &Name<'_>,
        all: &Resources<'_>,
        names: Names,
        depth: u32,
    ) -> Option<u64> {
        let Some(form) = all.get_x_object(name) else {
            return Some(0);
        };
        if form.dict().get::<Name<'_>>(SUBTYPE).as_deref() != Some(b"Form") {
            return Some(0);
        }
        let id = form.obj_id();
        // Without a list of its own, a drawing uses the names of what draws it.
        let own = form.dict().get::<Dict<'_>>(RESOURCES).map(Resources::new);
        let (inner, names, key) = match &own {
            Some(own) => (own, Names::Drawing(id), (id, None)),
            None => (all, names, (id, Some(names))),
        };
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        self.known.insert(key, None);
        let total = match form.decoded() {
            Ok(content) if Nesting::default().holds(&content) => {
                self.of(&content, inner, names, depth + 1)?
            }
            Ok(_) => return None,
            Err(_) => 0,
        };
        self.known.insert(key, Some(total));
        Some(total)
    }
}

fn text_len(shown: &Object<'_>) -> usize {
    match shown {
        Object::String(text) => text.as_bytes().len(),
        Object::Array(parts) => parts.iter::<Object<'_>>().map(|p| text_len(&p)).sum(),
        _ => 0,
    }
}
