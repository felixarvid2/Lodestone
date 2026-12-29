//! Constraint validation shared by submission, selectors and DOM bindings.
use super::{Document, Mutation, NodeId, forms as f};
use std::collections::HashSet;

mod adoption;

const MAX_REGISTRY_NODES: usize = 4096;
const MAX_ENTRY_BYTES: usize = 16 << 20;

fn entry_bytes(entries: &[(String, String)]) -> usize {
    entries.iter().map(|(n, v)| n.len() + v.len() + 16).sum()
}

// JS ValidityState uses these bits in the same order.
pub const MISSING: u16 = 1;
pub const TYPE: u16 = 2;
pub const PATTERN: u16 = 4;
pub const LONG: u16 = 8;
pub const SHORT: u16 = 16;
pub const UNDER: u16 = 32;
pub const OVER: u16 = 64;
pub const STEP: u16 = 128;
pub const BAD: u16 = 256;
pub const CUSTOM: u16 = 512;

#[derive(Clone, Debug, Default)]
pub(super) struct Registry {
    errors: crate::NodeMap<(u16, String)>,
    touched: crate::NodeSet,
    report: Option<NodeId>,
    pub(super) associated: crate::NodeMap<Vec<(String, String)>>,
    association_revision: u64,
    /// See [`Document::take_stale_owners`].
    stale_owners: bool,
    states: crate::NodeMap<HashSet<String>>,
}

impl Registry {
    pub(super) fn owners_changed(&mut self) {
        self.stale_owners = true;
    }
    pub(super) fn owners_stale(&self) -> bool {
        self.stale_owners && !self.associated.is_empty()
    }
    pub(super) fn take_stale_owners(&mut self) -> bool {
        std::mem::take(&mut self.stale_owners) && !self.associated.is_empty()
    }
    pub(super) fn forget(&mut self, n: NodeId) {
        self.errors.remove(&n);
        self.touched.remove(&n);
        if self.associated.remove(&n).is_some() {
            self.association_revision = self.association_revision.wrapping_add(1);
        }
        self.states.remove(&n);
        if self.report == Some(n) {
            self.report = None
        }
    }
}
fn email(s: &str) -> bool {
    let Some((user, domain)) = s.split_once('@') else {
        return false;
    };
    !user.is_empty()
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
        && domain.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

impl Document {
    pub fn associate_control(&mut self, id: NodeId) -> bool {
        if self.validation.associated.len() >= MAX_REGISTRY_NODES {
            return false;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) =
            self.validation.associated.entry(id)
        {
            slot.insert(Vec::new());
            self.validation.stale_owners = true;
            self.validation.association_revision =
                self.validation.association_revision.wrapping_add(1);
        }
        self.record(Mutation::State {
            node: id,
            what: crate::States::OTHER,
        });
        true
    }
    /// Custom control membership can change on upgrade without a tree edit.
    /// Pair this with tree_revision() when reusing form control identities.
    pub fn form_association_revision(&self) -> u64 {
        self.validation.association_revision
    }

    pub fn is_associated(&self, id: NodeId) -> bool {
        self.validation.associated.contains_key(&id)
    }
    pub fn set_custom_entries(&mut self, id: NodeId, items: Vec<(String, String)>) -> bool {
        let total = self
            .validation
            .associated
            .iter()
            .filter(|(k, _)| **k != id)
            .map(|(_, v)| entry_bytes(v))
            .sum::<usize>();
        if !self.is_associated(id)
            || items.len() > 1024
            || total + entry_bytes(&items) > MAX_ENTRY_BYTES
        {
            return false;
        }
        self.validation.associated.insert(id, items);
        true
    }
    pub fn custom_state(&self, id: NodeId, name: &str) -> bool {
        self.validation
            .states
            .get(&id)
            .is_some_and(|s| s.contains(name))
    }
    pub fn change_custom_state(&mut self, id: NodeId, name: String, on: bool) -> bool {
        if name.len() > 128
            || (!self.validation.states.contains_key(&id)
                && self.validation.states.len() >= MAX_REGISTRY_NODES)
        {
            return false;
        }
        let set = self.validation.states.entry(id).or_default();
        if on && set.len() >= 64 && !set.contains(&name) {
            return false;
        }
        let changed = if on {
            set.insert(name)
        } else {
            set.remove(&name)
        };
        if changed {
            self.record(Mutation::State {
                node: id,
                what: crate::States::OTHER,
            })
        }
        true
    }
    pub fn set_validity(&mut self, id: NodeId, flags: u16, message: String) -> bool {
        if flags == 0 {
            self.validation.errors.remove(&id);
        } else {
            if message.len() > 4096
                || (self.validation.errors.len() >= MAX_REGISTRY_NODES
                    && !self.validation.errors.contains_key(&id))
            {
                return false;
            }
            self.validation.errors.insert(id, (flags, message));
        }
        self.record(Mutation::State {
            node: id,
            what: crate::States::OTHER,
        });
        true
    }
    pub fn mark_interaction(&mut self, id: NodeId, on: bool) {
        let changed = if on {
            self.validation.touched.insert(id)
        } else {
            self.validation.touched.remove(&id)
        };
        if changed {
            self.record(Mutation::State {
                node: id,
                what: crate::States::OTHER,
            })
        }
    }
    pub fn will_validate(&self, id: NodeId) -> bool {
        let Some(e) = self.element(id) else {
            return false;
        };
        if f::is_disabled(self, id) || self.ancestors(id).any(|p| self.is_element(p, "datalist")) {
            return false;
        }
        let t = e.attr("type").unwrap_or("").to_ascii_lowercase();
        let readonly = e.attr("readonly").is_some();
        match e.name.as_str() {
            "input" => {
                !matches!(t.as_str(), "hidden" | "button" | "reset")
                    && (!readonly
                        || matches!(
                            t.as_str(),
                            "checkbox" | "radio" | "file" | "submit" | "image" | "range" | "color"
                        ))
            }
            "select" => true,
            "textarea" => !readonly,
            "button" => !matches!(t.as_str(), "button" | "reset"),
            _ => self.is_associated(id) && !readonly,
        }
    }
    pub fn validity_flags(&self, id: NodeId) -> u16 {
        let mut flags = self.validation.errors.get(&id).map_or(0, |p| p.0);
        let Some(e) = self.element(id) else {
            return flags;
        };
        let required = e.attr("required").is_some();
        let typ = e.attr("type").unwrap_or("text").to_ascii_lowercase();
        let mut flag = |b, test| {
            if test {
                flags |= b
            }
        };
        match e.name.as_str() {
            "select" => {
                let selected = f::selected_options(self, id);
                let placeholder = e.attr("multiple").is_none()
                    && e.attr("size")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(1)
                        <= 1
                    && selected.first().is_some_and(|&o| {
                        self.node(o).parent() == Some(id)
                            && f::options(self, id).first() == Some(&o)
                            && f::option_value(self, o).is_empty()
                    });
                flag(MISSING, required && (selected.is_empty() || placeholder));
                return flags;
            }
            "input" => match typ.as_str() {
                "checkbox" => {
                    flag(MISSING, required && !f::checkedness(self, id));
                    return flags;
                }
                "radio" => {
                    let group = f::radio_group(self, id);
                    let needed = required
                        || group.iter().any(|&n| {
                            self.element(n)
                                .is_some_and(|e| e.attr("required").is_some())
                        });
                    flag(
                        MISSING,
                        needed
                            && !f::checkedness(self, id)
                            && !group.iter().any(|&n| f::checkedness(self, n)),
                    );
                    return flags;
                }
                "file" => {
                    flag(MISSING, required && !self.files_selected(id));
                    return flags;
                }
                "submit" | "reset" | "image" | "button" | "hidden" | "range" | "color" => {
                    return flags;
                }
                _ => {}
            },
            "textarea" => {}
            _ => return flags,
        }
        let v = f::current_text(self, id);
        flag(MISSING, required && v.is_empty());
        if v.is_empty() {
            let fields = crate::date_fields::date_fields(self, id);
            flag(BAD, fields.is_some_and(|f| f.is_unfinished()));
            return flags;
        }
        let attr = |k: &str| e.attr(k);
        if e.name == "input" && (typ == "number" || crate::numeric::temporal(&typ)) {
            if let Some(x) = crate::numeric::parse(&typ, &v) {
                let scale = crate::numeric::Scale::new(e, &typ);
                let under = scale.min.is_some_and(|min| x < min);
                let over = scale.max.is_some_and(|max| x > max);
                let reversed =
                    typ == "time" && matches!((scale.min,scale.max),(Some(a),Some(b)) if a>b);
                flag(UNDER, under && (!reversed || over));
                flag(OVER, over && (!reversed || under));
                flag(STEP, scale.mismatch(x));
            } else {
                flag(BAD, true)
            }
            return flags;
        }
        let len = v.encode_utf16().count();
        flag(
            SHORT,
            attr("minlength")
                .and_then(|a| a.parse::<usize>().ok())
                .is_some_and(|min| len < min),
        );
        flag(
            LONG,
            attr("maxlength")
                .and_then(|a| a.parse::<usize>().ok())
                .is_some_and(|max| len > max),
        );
        if e.name == "input" {
            if typ == "email" {
                flag(
                    TYPE,
                    if attr("multiple").is_some() {
                        !v.split(',').all(|s| email(s.trim()))
                    } else {
                        !email(&v)
                    },
                );
            }
            if typ == "url" {
                flag(TYPE, url::Url::parse(&v).is_err());
            }
            if let Some(pat) = attr("pattern").filter(|p| p.len() <= 1024)
                && let Ok(re) = regex_lite::RegexBuilder::new(&format!(r"\A(?:{pat})\z"))
                    .size_limit(32768)
                    .nest_limit(32)
                    .build()
            {
                flag(PATTERN, v.len() > 65536 || !re.is_match(&v))
            }
        }
        flags
    }
    /// Whether the value of a control lies between its limits; `None` for one without limits or
    /// that is not validated (HTML §4.16.3, `:in-range` and `:out-of-range`).
    pub fn in_range(&self, id: NodeId) -> Option<bool> {
        let e = self.element(id).filter(|e| e.name == "input")?;
        let typ = e.attr("type")?.to_ascii_lowercase();
        let limited = match typ.as_str() {
            "range" => true,
            t if t == "number" || crate::numeric::temporal(t) => ["min", "max"].iter().any(|k| {
                e.attr(k)
                    .is_some_and(|v| crate::numeric::parse(&typ, v).is_some())
            }),
            _ => false,
        };
        (limited && self.will_validate(id)).then(|| self.validity_flags(id) & (UNDER | OVER) == 0)
    }
    pub fn matches_validity(&self, id: NodeId, valid: bool, user: bool) -> bool {
        if user && !self.validation.touched.contains(&id) {
            return false;
        }
        let ok = |n| !self.will_validate(n) || self.validity_flags(n) == 0;
        if !user && self.is_element(id, "form") {
            return f::form_controls(self, id).into_iter().all(ok) == valid;
        }
        if !user && self.is_element(id, "fieldset") {
            return self.descendants(id).all(ok) == valid;
        }
        self.will_validate(id) && ok(id) == valid
    }
    pub fn validation_message(&self, id: NodeId) -> String {
        if !self.will_validate(id) {
            return String::new();
        }
        if let Some((_, s)) = self.validation.errors.get(&id) {
            return s.clone();
        }
        let attr = |name| {
            self.element(id)
                .and_then(|e| e.attr(name))
                .unwrap_or_default()
        };
        let kind = attr("type").to_ascii_lowercase();
        match self.validity_flags(id).trailing_zeros() {
            0 if self.is_element(id, "select") => "Please select an item in the list.",
            0 if self.is_element(id, "input") => match kind.as_str() {
                "checkbox" => "Please check this box to continue.",
                "radio" => "Please select one of these options.",
                "file" => "Please select a file.",
                _ => "Please fill out this field.",
            },
            0 => "Please fill out this field.",
            1 if kind == "email" => "Please enter an email address.",
            1 if kind == "url" => "Please enter a URL.",
            1 => "Please enter a valid value.",
            2 => "Please match the requested format.",
            3 => "Please shorten this text.",
            4 => "Please lengthen this text.",
            5 => return format!("Value must be greater than or equal to {}.", attr("min")),
            6 => return format!("Value must be less than or equal to {}.", attr("max")),
            7 => "Please enter a valid step.",
            8 => "Please enter a number.",
            _ => "",
        }
        .into()
    }
    pub fn report_invalid(&mut self, id: NodeId) {
        self.validation.report = Some(id)
    }
    pub fn take_invalid(&mut self) -> Option<NodeId> {
        self.validation.report.take()
    }
}
