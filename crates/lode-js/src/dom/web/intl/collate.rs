//! Comparing strings the way a language orders them: CLDR's root order for the common scripts,
//! with the letters each Latin alphabet adds in their own places. Chinese characters keep the
//! order of their code points, where CLDR would sort them by reading.
use boa_engine::JsStr;
use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sensitivity {
    Base,
    Accent,
    Case,
    Variant,
}

pub struct Collator {
    pub sensitivity: Sensitivity,
    pub numeric: bool,
    pub upper_first: bool,
    pub ignore_punctuation: bool,
    own: std::ops::RangeInclusive<char>,
    /// A letter (or letters that count as one) and the place it has.
    tailored: Vec<(&'static str, u32, u32)>,
    /// The place of each ASCII character; 0 for one that does not count. None where the alphabet
    /// moves ASCII letters or reads several of them as one.
    ascii: Option<Box<[u32; 128]>>,
}

/// Letters after the first of each group sort after it as letters of their own; `=` joins
/// spellings of one letter.
const ALPHABETS: &[(&str, &str)] = &[
    ("sv fi", "z å ä=æ ö=ø"),
    ("da no nb nn", "z æ=ä ø=ö å=aa"),
    ("is", "a á,d ð,e é,i í,o ó,u ú,y ý,z þ æ=ä ö=ø å"),
    ("fo", "a á,d ð,i í,o ó,u ú,y ý,z æ=ä ø=ö å=aa"),
    ("es gl fil eu ast", "n ñ"),
    ("ca", "c ç,n ñ"),
    ("pl", "a ą,c ć,e ę,l ł,n ń,o ó,s ś,z ź ż"),
    ("cs", "c č,h ch,r ř,s š,z ž"),
    ("sk", "a ä,c č,h ch,o ô,s š,z ž"),
    ("hr bs", "c č ć,d dž đ,l lj,n nj,s š,z ž"),
    ("sl", "c č ć,d đ,s š,z ž"),
    (
        "hu",
        "c cs,d dz dzs,g gy,l ly,n ny,o ö=ő,s sz,t ty,u ü=ű,z zs",
    ),
    ("ro", "a ă â,i î,s ș=ş,t ț=ţ"),
    ("tr", "c ç,g ğ,h ı,o ö,s ş,u ü"),
    ("az", "c ç,e ə,g ğ,h x ı,k q,o ö,s ş,u ü"),
    ("et", "s š z ž,w õ ä ö ü"),
    ("lt", "c č,s š,z ž"),
    ("lv", "c č,g ģ,k ķ,l ļ,n ņ,r ŗ,s š,z ž"),
    ("vi", "a ă â,d đ,e ê,o ô ơ,u ư"),
    ("sq", "c ç,d dh,e ë,g gj,l ll,n nj,r rr,s sh,t th,x xh,z zh"),
];

/// The scripts that some languages sort before the others: from, to, and the languages.
const SCRIPTS: &[(char, char, &str)] = &[
    ('\u{400}', '\u{52f}', "be bg kk ky mk mn ru sr uk"),
    ('\u{370}', '\u{3ff}', "el"),
    ('\u{590}', '\u{5ff}', "he yi"),
    ('\u{600}', '\u{6ff}', "ar fa ur ps ug"),
    ('\u{530}', '\u{58f}', "hy"),
    ('\u{900}', '\u{97f}', "hi mr ne kok"),
    ('\u{980}', '\u{9ff}', "bn as"),
    ('\u{a00}', '\u{a7f}', "pa"),
    ('\u{a80}', '\u{aff}', "gu"),
    ('\u{b00}', '\u{b7f}', "or"),
    ('\u{b80}', '\u{bff}', "ta"),
    ('\u{c00}', '\u{c7f}', "te"),
    ('\u{c80}', '\u{cff}', "kn"),
    ('\u{d80}', '\u{dff}', "si"),
    ('\u{e00}', '\u{e7f}', "th"),
    ('\u{10a0}', '\u{10ff}', "ka"),
    ('\u{ac00}', '\u{d7a3}', "ko"),
];

/// Punctuation, then symbols, in CLDR's order.
const MARKS: &str = "_-,;:!?.'\"()[]{}@*/\\&#%";
const SYMBOLS: &str = "`^+<=>|~$";
const SPACE: u32 = 1 << 24;
const MARK: u32 = 2 << 24;
const SYMBOL: u32 = 3 << 24;
const DIGIT: u32 = 4 << 24;
/// The letters of the language's own script, where it sorts them first.
const OWN: u32 = 5 << 24;
const LETTER: u32 = 8 << 24;
/// Room between two letters for those an alphabet puts there.
const STEP: u32 = 16;

fn letter(c: char) -> u32 {
    LETTER + c as u32 * STEP
}

/// The levels of a string's sort key.
#[derive(Default)]
struct Key {
    primary: Vec<u32>,
    accents: Vec<u32>,
    cases: Vec<u8>,
}

impl Collator {
    pub fn new(
        language: &str,
        sensitivity: Sensitivity,
        numeric: bool,
        upper_first: bool,
        ignore_punctuation: bool,
    ) -> Self {
        let alphabet = ALPHABETS
            .iter()
            .find(|(l, _)| l.split(' ').any(|l| l == language))
            .map_or("", |a| a.1);
        let own = SCRIPTS
            .iter()
            .find(|(.., l)| l.split(' ').any(|l| l == language))
            .map_or('\u{1}'..='\0', |s| s.0..=s.1);
        let mut tailored = Vec::new();
        for group in alphabet.split(',') {
            let mut place = 0;
            for (i, item) in group.split(' ').enumerate() {
                if i == 0 {
                    place = item.chars().next().map_or(0, letter);
                    continue;
                }
                place += 1;
                tailored.extend(
                    item.split('=')
                        .enumerate()
                        .map(|(j, s)| (s, place, j as u32)),
                );
            }
        }
        // The longest spelling wins: `dzs` before `dz`.
        tailored.sort_by_key(|t| std::cmp::Reverse(t.0.len()));
        let mut collator = Self {
            sensitivity,
            numeric,
            upper_first,
            ignore_punctuation,
            own,
            tailored,
            ascii: None,
        };
        let moved = |t: &(&str, u32, u32)| t.0.starts_with(|c: char| c.is_ascii());
        if !collator.tailored.iter().any(moved) {
            let mut places = Box::new([0; 128]);
            for (c, place) in (0u8..).zip(places.iter_mut()) {
                let mut key = Key::default();
                collator.push(&mut key, c.to_ascii_lowercase().into(), false);
                *place = key.primary.first().copied().unwrap_or(0);
            }
            collator.ascii = Some(places);
        }
        collator
    }

    fn key(&self, s: &str) -> Key {
        let text = ComposingNormalizerBorrowed::new_nfc().normalize(s);
        let lower: Vec<(char, bool)> = text
            .chars()
            .flat_map(|c| {
                let upper = c.is_uppercase();
                c.to_lowercase().map(move |l| (l, upper))
            })
            .collect();
        let mut key = Key {
            primary: Vec::with_capacity(lower.len()),
            accents: Vec::with_capacity(lower.len()),
            cases: Vec::with_capacity(lower.len()),
        };
        let mut i = 0;
        'next: while i < lower.len() {
            if let Some(places) = &self.ascii
                && let Some(&place) = places.get(lower[i].0 as usize)
                && !(self.numeric && lower[i].0.is_ascii_digit())
            {
                if place != 0 {
                    key.push(place, 0, lower[i].1);
                }
                i += 1;
                continue;
            }
            for (spelling, place, variant) in &self.tailored {
                let n = spelling.chars().count();
                let here = lower[i..].iter().map(|c| c.0).take(n);
                if spelling.chars().eq(here) {
                    key.push(*place, *variant, lower[i].1);
                    i += n;
                    continue 'next;
                }
            }
            let (c, upper) = lower[i];
            if self.numeric && c.is_ascii_digit() {
                let end = lower[i..]
                    .iter()
                    .position(|c| !c.0.is_ascii_digit())
                    .map_or(lower.len(), |n| i + n);
                let run = lower[i..end].iter().map(|c| c.0).skip_while(|c| *c == '0');
                let digits: Vec<u32> = run.map(|c| c as u32).collect();
                // A longer number is larger.
                key.push(DIGIT + 0x1000 + digits.len() as u32, 0, false);
                key.primary.extend(digits);
                i = end;
                continue;
            }
            i += 1;
            self.push(&mut key, c, upper);
        }
        key
    }

    fn push(&self, key: &mut Key, c: char, upper: bool) {
        let spelled = match c {
            'æ' => "ae",
            'œ' => "oe",
            'ß' => "ss",
            'þ' => return key.push(letter('z') + STEP / 2, 0, upper),
            'ð' => return key.push(letter('d') + STEP / 2, 0, upper),
            'ŋ' => return key.push(letter('n') + STEP / 2, 0, upper),
            'ı' => return key.push(letter('i') + STEP / 2, 0, upper),
            'ø' => return key.push(letter('o'), 0x100, upper),
            'đ' => return key.push(letter('d'), 0x100, upper),
            'ħ' => return key.push(letter('h'), 0x100, upper),
            'ł' => return key.push(letter('l'), 0x100, upper),
            _ => "",
        };
        if !spelled.is_empty() {
            for s in spelled.chars() {
                key.push(letter(s), 0x101, upper);
            }
            return;
        }
        let mut buffer = [0; 4];
        let parts = DecomposingNormalizerBorrowed::new_nfd().normalize(c.encode_utf8(&mut buffer));
        for c in parts.chars() {
            if let Some(rank) = accent(c) {
                match key.accents.last_mut() {
                    Some(a) => *a = *a * 0x200 % 0x4000_0000 + rank,
                    None => key.accents.push(rank),
                }
                continue;
            }
            let place = |list: &str| list.find(c).map(|i| i as u32);
            let ignored = self.ignore_punctuation;
            if c.is_whitespace() {
                if !ignored {
                    key.push(SPACE + c as u32, 0, false);
                }
            } else if let Some(i) = place(MARKS) {
                if !ignored {
                    key.push(MARK + i, 0, false);
                }
            } else if matches!(c, '\u{2010}'..='\u{205e}' | '\u{a1}' | '\u{a7}' | '\u{ab}' | '\u{b6}' | '\u{b7}' | '\u{bb}' | '\u{bf}' | '\u{3001}'..='\u{3003}')
            {
                if !ignored {
                    key.push(MARK + 0x1000 + c as u32, 0, false);
                }
            } else if let Some(i) = place(SYMBOLS) {
                key.push(SYMBOL + i, 0, false);
            } else if let Some(d) = c.to_digit(10) {
                key.push(DIGIT + d, 0, false);
            } else if c.is_alphabetic() {
                let first = self.own.contains(&c);
                key.push(letter(c) - if first { LETTER - OWN } else { 0 }, 0, upper);
            } else if !c.is_control() {
                key.push(SYMBOL + 0x1000 + c as u32, 0, false);
            }
        }
    }

    pub fn compare(&self, a: JsStr<'_>, b: JsStr<'_>) -> Ordering {
        self.compare_ascii(a, b).unwrap_or_else(|| {
            let text = |s: JsStr<'_>| {
                let units = char::decode_utf16(s.iter());
                units.map(|c| c.unwrap_or('\u{fffd}')).collect::<String>()
            };
            self.compare_keys(&text(a), &text(b))
        })
    }

    /// The order of two strings whose ASCII characters decide it, without making their keys: a
    /// sort of a long list compares each string many times. None when more has to be read.
    fn compare_ascii(&self, a: JsStr<'_>, b: JsStr<'_>) -> Option<Ordering> {
        let places = self.ascii.as_deref()?;
        let mut sides = [Ascii::new(places, a), Ascii::new(places, b)];
        let mut case = Ordering::Equal;
        loop {
            let [x, y] = sides.each_mut().map(Ascii::next);
            // What follows an ASCII letter may be a mark that makes it another letter.
            let (x, y) = (x?, y?);
            let ((p, upper), (q, other)) = match (x, y) {
                (None, None) => break,
                (None, Some(_)) => return Some(Ordering::Less),
                (Some(_), None) => return Some(Ordering::Greater),
                (Some(x), Some(y)) => (x, y),
            };
            // A number is compared as a whole.
            let digit = |p: u32| self.numeric && (DIGIT..DIGIT + 10).contains(&p);
            if digit(p) && digit(q) {
                return None;
            }
            if p != q {
                return Some(p.cmp(&q));
            }
            case = case.then(upper.cmp(&other));
        }
        let cased = matches!(self.sensitivity, Sensitivity::Case | Sensitivity::Variant);
        Some(match case {
            _ if !cased => Ordering::Equal,
            case if self.upper_first => case.reverse(),
            case => case,
        })
    }

    fn compare_keys(&self, a: &str, b: &str) -> Ordering {
        let (a, b) = (self.key(a), self.key(b));
        let mut order = a.primary.cmp(&b.primary);
        if matches!(self.sensitivity, Sensitivity::Accent | Sensitivity::Variant) {
            order = order.then_with(|| a.accents.cmp(&b.accents));
        }
        if matches!(self.sensitivity, Sensitivity::Case | Sensitivity::Variant) {
            let case = a.cases.cmp(&b.cases);
            order = order.then(if self.upper_first {
                case.reverse()
            } else {
                case
            });
        }
        order
    }
}

/// The characters of a string that count, with their places, up to the last one that ASCII alone
/// decides.
struct Ascii<'a> {
    places: &'a [u32; 128],
    text: JsStr<'a>,
    at: usize,
}

impl<'a> Ascii<'a> {
    fn new(places: &'a [u32; 128], text: JsStr<'a>) -> Self {
        Self {
            places,
            text,
            at: 0,
        }
    }

    /// The next place, and whether the letter is upper case; `Some(None)` at the end of the
    /// string, and None where a character that is not ASCII is, or follows.
    fn next(&mut self) -> Option<Option<(u32, bool)>> {
        while let Some(unit) = self.text.get(self.at) {
            let place = *self.places.get(usize::from(unit))?;
            if self.text.get(self.at + 1).is_some_and(|next| next > 127) {
                return None;
            }
            self.at += 1;
            if place != 0 {
                return Some(Some((place, (65..=90).contains(&unit))));
            }
        }
        Some(None)
    }
}

impl Key {
    fn push(&mut self, primary: u32, accent: u32, upper: bool) {
        self.primary.push(primary);
        self.accents.push(accent);
        self.cases.push(u8::from(upper));
    }
}

/// The order of the marks that decompose from letters.
fn accent(c: char) -> Option<u32> {
    const ORDER: &str = "\u{301}\u{300}\u{306}\u{302}\u{30c}\u{30a}\u{308}\u{30b}\u{303}\u{307}\u{327}\u{328}\u{304}";
    if let Some(i) = ORDER.chars().position(|m| m == c) {
        return Some(i as u32 + 1);
    }
    matches!(c, '\u{300}'..='\u{36f}').then(|| c as u32 - 0x300 + 0x20)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(c: &Collator, a: &str, b: &str) -> Ordering {
        let units = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        c.compare(JsStr::Utf16(&units(a)), JsStr::Utf16(&units(b)))
    }

    fn sorted(language: &str, words: &str) -> String {
        let c = Collator::new(language, Sensitivity::Variant, false, false, false);
        let mut list: Vec<&str> = words.split(' ').collect();
        list.sort_by(|a, b| compare(&c, a, b));
        list.join(" ")
    }

    #[test]
    fn letters_take_the_places_their_alphabet_gives_them() {
        assert_eq!(sorted("sv", "ö z å a ä B o"), "a B o z å ä ö");
        assert_eq!(sorted("de", "ö z å a ä B o"), "a å ä B o ö z");
        assert_eq!(
            sorted("da", "Aalborg Zoo Ærø Abe Ørsted"),
            "Abe Zoo Ærø Ørsted Aalborg"
        );
        assert_eq!(
            sorted("cs", "chata cena hora ihned"),
            "cena hora chata ihned"
        );
        assert_eq!(
            sorted("en", "résumé resume Resume résume"),
            "resume Resume résume résumé"
        );
        assert_eq!(sorted("sv", "б a α"), "a α б");
        assert_eq!(sorted("ru", "б a α 1"), "1 б a α");
    }

    #[test]
    fn levels_decide_in_turn() {
        let c = |s| Collator::new("en", s, true, false, false);
        assert_eq!(compare(&c(Sensitivity::Base), "Ä", "a"), Ordering::Equal);
        assert_eq!(compare(&c(Sensitivity::Accent), "A", "a"), Ordering::Equal);
        assert_eq!(
            compare(&c(Sensitivity::Accent), "ä", "a"),
            Ordering::Greater
        );
        assert_eq!(compare(&c(Sensitivity::Case), "ä", "a"), Ordering::Equal);
        assert_eq!(compare(&c(Sensitivity::Case), "A", "a"), Ordering::Greater);
        assert_eq!(
            compare(&c(Sensitivity::Variant), "a 10", "a 9"),
            Ordering::Greater
        );
        assert_eq!(
            compare(&c(Sensitivity::Variant), "a 010", "a 10"),
            Ordering::Equal
        );
    }

    #[test]
    fn strings_compare_the_same_with_and_without_their_keys() {
        let mut seed = 7u32;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % n
        };
        let letters: Vec<char> = "aAbBzZ019 -_.$~\u{1}\u{7f}åÅé\u{30a}\u{301}ßб漢😀"
            .chars()
            .collect();
        let (mut decided, mut differ) = (0, 0);
        for language in ["en", "sv", "da", "cs", "az", "ru"] {
            for (flags, sensitivity) in [
                Sensitivity::Base,
                Sensitivity::Accent,
                Sensitivity::Case,
                Sensitivity::Variant,
            ]
            .into_iter()
            .cycle()
            .take(16)
            .enumerate()
            {
                let flag = |bit: usize| (flags / 4) & bit != 0;
                let c = Collator::new(language, sensitivity, flag(1), flag(2), flags % 3 == 0);
                for _ in 0..300 {
                    // Mostly ASCII, and with a shared start, as the lists of a page are.
                    let mut word = |start: &str| {
                        let mut s = start.to_owned();
                        for _ in 0..next(5) {
                            let most = if next(3) == 0 { letters.len() } else { 17 };
                            s.push(letters[next(most)]);
                        }
                        s
                    };
                    let start = word("");
                    let (a, b) = (word(&start), word(&start));
                    let keys = c.compare_keys(&a, &b);
                    assert_eq!(compare(&c, &a, &b), keys, "{language} {flags} {a:?} {b:?}");
                    let units: Vec<u16> = a.encode_utf16().collect();
                    let other: Vec<u16> = b.encode_utf16().collect();
                    decided += usize::from(
                        c.compare_ascii(JsStr::Utf16(&units), JsStr::Utf16(&other))
                            .is_some(),
                    );
                    differ += usize::from(keys != Ordering::Equal);
                }
            }
        }
        assert!(decided > 5_000 && differ > 5_000, "{decided} {differ}");
    }
}
