//! The selected files of a form, read for the host's native `multipart/form-data` submission
//! (HTML §4.10.21.4: a file control contributes one entry per selected file).
//!
//! The bytes come only from the private selection store (`devices::selection`) and the private
//! Blob reader, the same path the `FormData` encoder uses: no public `files`, `File.name`,
//! `FileList` iterator or `length` getter is consulted, so a page that replaces them changes
//! nothing and runs no code here. Nothing reads the filesystem: a selection only ever holds bytes
//! the host's picker (or a drop) supplied.
//!
//! The work is bounded before it is done: at most [`MAX_FORM_PARTS`] files and at most
//! [`MAX_REQUEST_BODY_BYTES`] of file bytes, names and types together; reading stops at the
//! first file over either budget and the submission is refused. The Blob reader refuses a Blob
//! larger than the remaining byte budget before it copies it, so no submission copies more.

use super::{MAX_FORM_PARTS, MAX_REQUEST_BODY_BYTES};
use crate::dom::{Shared, devices::selection, web};
use boa_engine::{Context, JsObject, JsValue, js_string};
use lode_dom::{NodeId, forms};
use std::rc::Rc;

/// One selected file, copied out of the realm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectedFile {
    /// The file name (`File.name`, private state).
    pub name: String,
    /// The file type (`Blob.type`, private state, already printable lowercase ASCII or empty).
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// Why the files of a form were not read.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FormFilesError {
    /// More than [`MAX_REQUEST_BODY_BYTES`] of files, or a file the Blob reader refused.
    TooLarge,
    /// More than [`MAX_FORM_PARTS`] files.
    TooMany,
}

/// The files of one submission.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormFiles {
    /// The selection of each file control of the entry list that has a non-empty one, in tree
    /// order. A file control that is not listed has no selection.
    pub controls: Vec<(NodeId, Vec<SelectedFile>)>,
    /// For a list edited by a `formdata` listener: the file of each entry (by index) whose
    /// value is a `File`.
    pub entries: Vec<(usize, SelectedFile)>,
}

/// The submission's file budget.
pub(in crate::dom) struct Budget {
    bytes: usize,
    files: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Budget {
            bytes: MAX_REQUEST_BODY_BYTES,
            files: MAX_FORM_PARTS,
        }
    }
}

impl Budget {
    fn charge(&mut self, file: &SelectedFile) -> Result<(), FormFilesError> {
        self.files = self.files.checked_sub(1).ok_or(FormFilesError::TooMany)?;
        let len = file
            .bytes
            .len()
            .checked_add(file.name.len())
            .and_then(|n| n.checked_add(file.content_type.len()))
            .ok_or(FormFilesError::TooLarge)?;
        self.bytes = self
            .bytes
            .checked_sub(len)
            .ok_or(FormFilesError::TooLarge)?;
        Ok(())
    }
}

/// Copies the File or Blob `value` through the private Blob reader. `None` when it is not one.
pub(in crate::dom) fn read_file(
    ctx: &mut Context,
    value: &JsValue,
    budget: &mut Budget,
) -> Result<Option<SelectedFile>, FormFilesError> {
    // The reader refuses (throws) a Blob larger than the remaining byte budget (at most 1 MiB)
    // before it copies anything, so one submission never copies more than its budget.
    let limit = JsValue::from(budget.bytes as f64);
    let record = web::blob_bytes(&JsValue::undefined(), &[value.clone(), limit], ctx)
        .map_err(|_| FormFilesError::TooLarge)?;
    let Some(record) = record.as_object() else {
        return Ok(None);
    };
    // `["File", bytes, type, name, last]` or `["Blob", bytes, type]`: read only indexes the
    // record owns, so no accessor on `Array.prototype` is ever reached.
    let field =
        |i: u32, ctx: &mut Context| record.get(i, ctx).map_err(|_| FormFilesError::TooLarge);
    let is_file = field(0, ctx)?
        .as_string()
        .is_some_and(|k| k.to_std_string_lossy() == "File");
    let bytes = field(1, ctx)?;
    let bytes = web::byte_source(&bytes, ctx).map_err(|_| FormFilesError::TooLarge)?;
    let string = |v: JsValue| {
        v.as_string()
            .map(|s| s.to_std_string_lossy())
            .unwrap_or_default()
    };
    let content_type = string(field(2, ctx)?);
    // A Blob (not a File) has no name; FormData calls it "blob".
    let name = if is_file {
        string(field(3, ctx)?)
    } else {
        "blob".to_owned()
    };
    let file = SelectedFile {
        name,
        content_type,
        bytes,
    };
    budget.charge(&file)?;
    Ok(Some(file))
}

/// The selected files of the file controls in the `multipart/form-data` entry list of `form`.
/// Controls whose entry list cannot be built (over a limit) give no files: the host builds the
/// same list and refuses the submission itself.
pub(in crate::dom) fn collect(
    ctx: &mut Context,
    s: &Rc<Shared>,
    form: NodeId,
    submitter: Option<NodeId>,
    budget: &mut Budget,
) -> Result<Vec<(NodeId, Vec<SelectedFile>)>, FormFilesError> {
    // Find the records with the document borrowed, then read the blobs without it.
    let records: Vec<(NodeId, JsObject)> = {
        let Ok(doc) = s.doc() else {
            return Ok(Vec::new());
        };
        let Ok(entries) =
            forms::entry_list_with_files(&doc, form, submitter, MAX_REQUEST_BODY_BYTES, &|n| {
                forms::html_direction(&doc, n)
            })
        else {
            return Ok(Vec::new());
        };
        entries
            .iter()
            .filter_map(|e| match e {
                forms::Entry::File { control, .. } => Some(*control),
                forms::Entry::Text { .. } => None,
            })
            .filter_map(|id| {
                selection::record(ctx, s, &doc, id)
                    .as_object()
                    .map(|o| (id, o))
            })
            .collect()
    };
    let mut out = Vec::new();
    for (id, record) in records {
        // `{view, files}` is a private null-prototype record; `files` is the selection's own
        // private array, never the public FileList.
        let files = record
            .get(js_string!("files"), ctx)
            .ok()
            .and_then(|v| v.as_object());
        let Some(files) = files else { continue };
        let len = files
            .get(js_string!("length"), ctx)
            .ok()
            .and_then(|v| v.as_number())
            .unwrap_or(0.0);
        if !(0.0..=MAX_FORM_PARTS as f64).contains(&len) {
            return Err(FormFilesError::TooMany);
        }
        let mut selected = Vec::new();
        for i in 0..len as u32 {
            let Ok(value) = files.get(i, ctx) else {
                continue;
            };
            if let Some(file) = read_file(ctx, &value, budget)? {
                selected.push(file);
            }
        }
        if !selected.is_empty() {
            out.push((id, selected));
        }
    }
    Ok(out)
}

/// [`collect`] with a fresh budget, for a submission that is a `multipart/form-data` `POST`;
/// nothing (and no work) for any other.
pub(crate) fn for_submission(
    ctx: &mut Context,
    s: &Rc<Shared>,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Result<FormFiles, FormFilesError> {
    let multipart = s
        .doc()
        .is_ok_and(|doc| forms::is_multipart_post(&doc, form, submitter));
    if !multipart {
        return Ok(FormFiles::default());
    }
    Ok(FormFiles {
        controls: collect(ctx, s, form, submitter, &mut Budget::default())?,
        entries: Vec::new(),
    })
}
