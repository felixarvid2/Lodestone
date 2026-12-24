//! Picker state is owned by the control, even between turns with no JS wrapper.
use lode_js::{
    JsContext, Limits, Value,
    dom::{
        HostEvent, HostEventKind, HostTarget,
        permissions::{Decision, PickedFile, Request},
    },
};
use std::{cell::RefCell, rc::Rc};

type Page = Rc<RefCell<lode_dom::Document>>;

fn page(test: fn(&mut JsContext, &Page)) {
    const HTML: &str = "<!doctype html><form><input type=file name=picture required>\
                        <input type=file name=other></form>";
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(move || {
            let doc = Rc::new(RefCell::new(lode_html::parse_document(HTML).document));
            let mut c = JsContext::new(Limits::default());
            c.set_permission_handler(false, |request| match request {
                Request::Picker { kind, .. } if kind == "file" => {
                    Decision::Files(vec![PickedFile {
                        name: "chosen.png".into(),
                        content_type: "image/png".into(),
                        last_modified: 17,
                        bytes: vec![0, 255, 42],
                    }])
                }
                _ => Decision::Deny,
            });
            c.attach_document(doc.clone()).unwrap();
            let key = HostEvent {
                kind: HostEventKind::Keyboard,
                key: "Enter".into(),
                ..HostEvent::new("keydown", true, true)
            };
            c.dispatch_event(HostTarget::Window, &key).unwrap();
            check(&mut c, "document.querySelector('input').showPicker(); true");
            test(&mut c, &doc);
        })
        .unwrap()
        .join()
        .unwrap();
}

fn check(c: &mut JsContext, code: &str) {
    assert_eq!(c.eval(code), Ok(Value::Bool(true)), "{code}");
}

#[test]
fn the_control_keeps_its_file_list_when_the_input_wrapper_is_collected() {
    page(|c, _| {
        check(
            c,
            r#"const saved=document.querySelector('input').files;
            saved.length===1 && saved[0].name==="chosen.png""#,
        );
        c.collect_garbage();
        c.collect_garbage();
        check(
            c,
            r#"const input=document.querySelector('input');
            input.files===saved && input.files.item(0)===saved[0] &&
            input.value==="C:\\fakepath\\chosen.png" && input.validity.valid"#,
        );
    });
}

#[test]
fn a_new_wrapper_can_still_clear_the_picked_files() {
    page(|c, _| {
        c.collect_garbage();
        c.collect_garbage();
        check(
            c,
            r#"const input=document.querySelector('input');
            input.files.length===1 && input.files[0].lastModified===17 &&
            input.files[0].type==="image/png" && input.files[0].size===3"#,
        );
        check(
            c,
            r#"input.value="";input.files.length===0 && input.validity.valueMissing"#,
        );
    });
}

#[test]
fn adopting_the_form_transfers_picked_files_but_importing_never_copies_them() {
    page(|c, _| {
        check(
            c,
            r#"const saved=document.querySelector('input').files;
            const form=document.querySelector('form');
            const other=new DOMParser().parseFromString("<body></body>","text/html");
            const copy=other.importNode(form,true);
            copy.querySelector('input').files.length===0"#,
        );
        c.collect_garbage();
        check(
            c,
            r#"other.adoptNode(form);const input=form.querySelector('input');
            input.files===saved && input.validity.valid && copy.querySelector('input').files.length===0"#,
        );
        check(
            c,
            r#"document.body.appendChild(document.adoptNode(form));
            input.files===saved && input.validity.valid"#,
        );
    });
}

#[test]
fn assignment_shares_the_list_but_clears_and_resets_are_independent() {
    page(|c, _| {
        check(
            c,
            r#"const [a,b]=document.querySelectorAll("input");
            const old=a.files; b.files=old; a.value=null;
            b.files===old && !a.files.length && b.files[0].name==="chosen.png""#,
        );
        check(
            c,
            r#"a.files=old; a.type="text"; a.type="file";
            !a.files.length && b.files===old"#,
        );
        check(
            c,
            r#"a.form.reset(); !b.files.length && old[0].name==="chosen.png""#,
        );
    });
}

#[test]
fn a_saved_list_does_not_pin_a_detached_control_or_follow_a_reused_slot() {
    page(|c, doc| {
        let before = doc.borrow().live_count();
        check(
            c,
            r#"const keep = document.querySelector("input").files;
            document.querySelector("input").remove(); true"#,
        );
        c.collect_garbage();
        assert_eq!(doc.borrow_mut().collect(), 1);
        assert_eq!(doc.borrow().live_count(), before - 1);
        check(
            c,
            r#"const fresh=document.createElement("input");fresh.type="file";
            fresh.files.length===0 && keep[0].name==="chosen.png""#,
        );
    });
}

#[test]
fn assigning_one_list_is_bounded_and_reset_frees_a_place() {
    page(|c, _| {
        check(
            c,
            r#"const first=document.querySelector("input"), list=first.files;
            const extra=document.querySelectorAll("input")[1], copies=[first]; true"#,
        );
        for _ in 0..16 {
            check(
                c,
                r#"for(let i=0;i<64 && copies.length<1024;i++){
                const next=first.cloneNode();next.files=list;copies.push(next);
            } true"#,
            );
        }
        check(
            c,
            r#"let err;
            try{extra.files=list}catch(e){err=e.name}
            copies[1023].files=list;
            err==="QuotaExceededError" && !extra.files.length && copies[1023].files===list"#,
        );
        check(
            c,
            r#"first.form.reset();extra.files=list;
            first.files.length===0 && extra.files===list"#,
        );
    });
}

#[test]
fn case_changes_preserve_selection_but_removing_type_drops_it() {
    page(|c, _| {
        check(
            c,
            r#"const input=document.querySelector("input"), saved=input.files;
            input.setAttribute("type","FiLe");
            input.files===saved && input.validity.valid && input.value.endsWith("chosen.png")"#,
        );
        check(
            c,
            r#"input.removeAttribute("type");input.type="file";
            input.files!==saved && input.files.length===0 && input.validity.valueMissing"#,
        );
    });
}

#[test]
fn selectedness_only_logs_transitions_as_state_changes() {
    page(|c, doc| {
        doc.borrow_mut().enable_mutation_log();
        doc.borrow_mut().take_mutations();
        check(
            c,
            r#"const [a,b] = document.querySelectorAll("input");
            b.files=a.files; b.files=a.files; b.value=""; b.value="";
            !b.files.length"#,
        );
        let batch = doc.borrow_mut().take_mutations();
        assert!(!batch.overflowed);
        assert!(
            matches!(batch.records.as_slice(),
            [lode_dom::Mutation::State{node:a,..},lode_dom::Mutation::State{node:b,..}] if a==b),
            "{batch:?}"
        );
    });
}

#[test]
fn picking_is_user_interaction_but_file_list_assignment_is_not() {
    page(|c, _| {
        check(
            c,
            r#"const [a,b]=document.querySelectorAll("input");
            b.files=a.files;
            a.matches(":user-valid") && b.matches(":valid") && !b.matches(":user-valid")"#,
        );
        check(c, r#"a.value="";a.matches(":user-invalid")"#);
        check(
            c,
            r#"a.form.reset();!a.matches(":user-invalid") && a.matches(":invalid")"#,
        );
    });
}

#[test]
fn cleared_file_state_follows_adoption_during_value_conversion() {
    page(|c, _| {
        check(
            c,
            r#"
          const f=document.querySelector("input"), saved=f.files;
          const d=new DOMParser().parseFromString("<p></p>","text/html");
          let calls=0;
          f.value={toString(){++calls;d.adoptNode(f);return ""}};
          calls===1 && f.ownerDocument===d && !f.files.length && f.value==="" &&
              f.validity.valueMissing && saved.item(0).name==="chosen.png"
        "#,
        );
    });
}

#[test]
fn text_and_default_values_are_written_to_the_adopted_control() {
    page(|c, _| {
        check(
            c,
            r#"
          const other=new DOMParser().parseFromString("<p></p>","text/html");
          const text=document.createElement("input"), area=document.createElement("textarea");
          text.value={toString(){other.adoptNode(text);return "abc"}};
          text.defaultValue={toString(){document.adoptNode(text);return "default"}};
          area.value={toString(){other.adoptNode(area);return "line\n2"}};
          area.defaultValue={toString(){document.adoptNode(area);return "reset"}};
          text.ownerDocument===document && text.value==="abc" && text.defaultValue==="default" &&
              area.ownerDocument===document && area.value==="line\n2" && area.defaultValue==="reset"
        "#,
        );
    });
}

#[test]
fn input_value_conversions_observe_the_final_type_and_leave_explicit_exceptions_intact() {
    page(|c, _| {
        check(
            c,
            r#"
          const input=document.createElement("input");
          const d=new DOMParser().parseFromString("<p></p>","text/html");
          let error;
          try{input.value={toString(){
              d.adoptNode(input);input.type="file";return "unavailable";
          }}}catch(e){error=e.name}
          const original=document.querySelector("input"), saved=original.files, sentinel={};
          let caught;
          try{original.value={toString(){d.adoptNode(original);throw sentinel}}}catch(e){caught=e}
          error==="InvalidStateError" && !input.files.length && original.files===saved &&
            caught===sentinel && saved.length===1
        "#,
        );
    });
}

#[test]
fn adopted_inputs_keep_dirty_values_checkedness_and_selection_until_reset() {
    page(|c, _| {
        check(
            c,
            r#"
          const f=document.createElement("form");
          f.innerHTML="<input value='initial'><textarea>text</textarea><input type=checkbox checked>";
          document.body.appendChild(f);
          const [field,area,box]=f.elements;
          field.value="ab🎉cd";field.setSelectionRange(1,4,"backward");
          area.value="u\nv";area.setSelectionRange(1,2,"forward");
          box.checked=false;
          const d=new DOMParser().parseFromString("<p></p>","text/html");
          d.adoptNode(f);
          field.value==="ab🎉cd" && field.defaultValue==="initial" &&
            field.selectionStart===1 && field.selectionEnd===4 && field.selectionDirection==="backward" &&
            area.value==="u\nv" && area.selectionStart===1 && area.selectionEnd===2 &&
            area.selectionDirection==="forward" && box.defaultChecked && !box.checked
        "#,
        );
        check(
            c,
            r#"
          document.body.appendChild(document.adoptNode(f));
          const preserved=field.value==="ab🎉cd" && area.value==="u\nv" && !box.checked;
          f.reset();
          preserved && field.value==="initial" && area.value==="text" && box.checked
        "#,
        );
    });
}

#[test]
fn file_list_methods_require_a_real_receiver_and_item_requires_an_index() {
    page(|c, _| {
        check(
            c,
            r#"
          const selected=document.querySelector("input").files;
          const p=FileList.prototype, desc=Object.getOwnPropertyDescriptor(p,"length");
          const throws=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
          const fake=Object.create(p);
          let reads=0;
          desc && desc.enumerable && desc.configurable && desc.set===undefined &&
            desc.get.call(selected)===1 && !Object.hasOwn(selected,"length") &&
            Object.prototype.toString.call(selected)==="[object FileList]" &&
            throws(()=>new FileList()) && throws(()=>desc.get.call(fake)) &&
            throws(()=>p[Symbol.iterator].call(fake)) && throws(()=>selected.item()) &&
            throws(()=>p.item.call(fake,{valueOf(){reads++}})) && !reads &&
            selected.item(undefined)===selected[0] && selected.item(-1)===null &&
            selected.item(4294967296)===selected[0]
        "#,
        );
    });
}

#[test]
fn file_list_consumers_ignore_shadowed_length_and_file_metadata() {
    page(|c, _| {
        check(
            c,
            r#"
          const [a,b]=document.querySelectorAll("input"), list=a.files, file=list[0];
          let traps=0;
          const trap=()=>{traps++;throw new Error("public getter")};
          Object.defineProperty(list,"length",{get:trap});
          Object.defineProperty(file,"name",{get:trap});
          b.files=list;
          a.value="";
          b.files===list && b.value==="C:\\fakepath\\chosen.png" &&
              list.item(0)===file && Array.from(list)[0]===file && !traps
        "#,
        );
    });
}

#[test]
fn picker_members_reject_foreign_receivers_before_converting_arguments() {
    page(|c, _| {
        check(
            c,
            r#"
          const proto=HTMLInputElement.prototype;
          const div=document.createElement("div"), plain=document.createElement("input");
          const rejects=fn=>{try{fn();return false}catch(e){return e.name==="TypeError"}};
          let touched=false;
          const arg={toString(){touched=true;return "bad"}};
          ["files","accept","multiple","webkitdirectory","value"].every(key=>{
              const d=Object.getOwnPropertyDescriptor(proto,key);
              return rejects(()=>d.get.call(div))&&rejects(()=>d.set.call(div,arg));
          }) && rejects(()=>proto.showPicker.call(div)) && !touched &&
          rejects(()=>{plain.files={}}) && rejects(()=>{plain.accept=Symbol()}) &&
          plain.files===null && !div.hasAttribute("accept") && !div.hasAttribute("multiple")
        "#,
        );
    });
}

#[test]
fn a_selection_holds_as_much_as_a_blob_and_not_a_byte_more() {
    std::thread::Builder::new()
        .stack_size(128 << 20)
        .spawn(|| {
            const MAX: usize = 16 << 20;
            let html = "<!doctype html><input type=file multiple>";
            let doc = Rc::new(RefCell::new(lode_html::parse_document(html).document));
            let mut c = JsContext::new(Limits::default());
            // The first answer is exactly at the limit, the second one byte over in two files.
            let calls = std::cell::Cell::new(0);
            c.set_permission_handler(false, move |request| match request {
                Request::Picker { kind, .. } if kind == "file" => {
                    calls.set(calls.get() + 1);
                    let sizes = match calls.get() {
                        1 => vec![MAX],
                        _ => vec![MAX, 1],
                    };
                    Decision::Files(
                        sizes
                            .into_iter()
                            .map(|n| PickedFile {
                                name: "photo.jpg".into(),
                                content_type: "image/jpeg".into(),
                                last_modified: 0,
                                bytes: vec![1; n],
                            })
                            .collect(),
                    )
                }
                _ => Decision::Deny,
            });
            c.attach_document(doc).unwrap();
            let key = HostEvent {
                kind: HostEventKind::Keyboard,
                key: "Enter".into(),
                ..HostEvent::new("keydown", true, true)
            };
            c.dispatch_event(HostTarget::Window, &key).unwrap();
            check(
                &mut c,
                "var input=document.querySelector('input'); input.showPicker(); \
                 input.files[0].size===16777216",
            );
            c.dispatch_event(HostTarget::Window, &key).unwrap();
            check(
                &mut c,
                "var error; try{input.showPicker()}catch(e){error=e.name} \
                 error==='QuotaExceededError' && input.files.length===1",
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
