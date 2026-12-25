use lode_js::{JsContext, Limits, Value};
use std::{cell::RefCell, rc::Rc};

fn check(script: &'static str, expected: &'static str) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let d = lode_html::parse_document("<body><p id=p title=old>abc</p><div></div></body>")
                .document;
            // Some of these make tens of thousands of records, which a debug build on a busy
            // machine does not always do in the second that a script has.
            let mut js = JsContext::new(Limits {
                deadline: None,
                ..Limits::default()
            });
            js.attach_document(Rc::new(RefCell::new(d))).unwrap();
            js.eval("const p=document.getElementById('p'),out=[],t=p.firstChild;")
                .unwrap();
            js.eval(script).unwrap();
            assert_eq!(js.eval("out.join('|')"), Ok(Value::String(expected.into())));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn filter_old_value_and_one_record_for_overlapping_registrations() {
    check(
        r#"
        const mo=new MutationObserver(function(rs,o){
            out.push(this===o,o===mo,rs.length);
            for (const r of rs) out.push(r instanceof MutationRecord,r.target===p,r.type,r.attributeName,
                String(r.oldValue),r.addedNodes instanceof NodeList,r.removedNodes.length);
        });
        mo.observe(document,{subtree:true,attributeFilter:new Set(['title'])});
        mo.observe(p,{attributeFilter:['title'],attributeOldValue:true});
        p.id='ignored'; p.title='changed'; p.removeAttribute('title'); p.title='new';
        out.push('sync');
    "#,
        "sync|true|true|3|true|true|attributes|title|old|true|0|true|true|attributes|title|changed|true|0|true|true|attributes|title|null|true|0",
    );
}

#[test]
fn old_text_and_removed_subtree_follow_the_mutation_site() {
    check(
        r#"
        const mo = new MutationObserver(rs=>{
            for (const r of rs) out.push(r.type,r.target===t,r.oldValue,r.removedNodes[0]===p,r.nextSibling===div);
            t.data='after';
        });
        const div=p.nextSibling;
        mo.observe(document.body,{childList:true,subtree:true,characterDataOldValue:true});
        t.data='d'; p.remove(); t.textContent='e';
    "#,
        "characterData|true|abc|false|false|childList|false||true|true|characterData|true|d|false|false",
    );
}

#[test]
fn replace_methods_queue_single_records_with_static_node_lists() {
    check(
        r#"
        const mo = new MutationObserver(()=>out.push('unexpected'));
        mo.observe(p,{childList:true,subtree:true});
        p.innerHTML='<a>x</a><b>y</b><i>z</i>';
        const a=p.firstChild,b=a.nextSibling,i=b.nextSibling;
        p.replaceChild(t,b); p.textContent='ok';
        const records=mo.takeRecords();
        out.push(records.length,mo.takeRecords().length);
        const [one,two,three]=records;
        out.push(one.target===p,one.addedNodes.length,one.addedNodes.item(1)===b,one.removedNodes[0]===t,
            two.addedNodes[0]===t,two.removedNodes[0]===b,two.previousSibling===a,two.nextSibling===i,
            three.removedNodes.length,three.addedNodes[0].data);
    "#,
        "3|0|true|3|true|true|true|true|true|true|3|ok",
    );
}

#[test]
fn reactions_run_in_microtask_order_and_callback_writes_start_another_batch() {
    check(
        r#"
        const a = new MutationObserver(rs=>{
            out.push(rs.map(r=>r.attributeName).join());
            if (rs.length===2) p.classList.add('once');
        });
        a.observe(p,{attributes:true});
        Promise.resolve().then(()=>out.push('before'));
        p.classList.add('x');
        Promise.resolve().then(()=>out.push('after'));
        p.dataset.x=42;
        out.push('sync');
    "#,
        "sync|before|class,data-x|after|class",
    );
}

#[test]
fn token_writes_flush_custom_reactions_before_return_and_notify_before_later_promises() {
    check(
        r#"
        class Tokens extends HTMLElement {
            static get observedAttributes() { return ['class']; }
            attributeChangedCallback(name, old, value) { out.push('changed', old, value); }
        }
        customElements.define('x-tokens',Tokens);
        const el=document.createElement('x-tokens');
        const mo=new MutationObserver(rs=>out.push('records',rs.length));
        mo.observe(el,{attributes:true});
        el.classList.add('first');
        out.push('sync');
        Promise.resolve().then(()=>out.push('then'));
        el.classList.replace('first','second');
    "#,
        "changed||first|sync|changed|first|second|records|2|then",
    );
}

#[test]
fn invoker_target_writes_queue_at_the_setter_including_removal_in_the_callback() {
    check(
        r#"
        const button=document.createElement('button');
        const mo=new MutationObserver(records=>{
            out.push(records.map(r=>r.attributeName).join());
            if (records.length===2) button.commandForElement=null;
        });
        mo.observe(button,{attributes:true});
        Promise.resolve().then(()=>out.push('before'));
        button.commandForElement=p;
        Promise.resolve().then(()=>out.push('after'));
        button.popoverTargetElement=p;
        out.push('sync');
    "#,
        "sync|before|commandfor,popovertarget|after|commandfor",
    );
}

#[test]
fn disconnect_and_reobserve_replace_rules_without_replaying_edits() {
    check(
        r#"
        const mo = new MutationObserver(rs=>out.push('ok',rs.length,rs[0].attributeName,rs[0].oldValue===null));
        mo.observe(p,{attributes:true}); p.id='a'; mo.disconnect(); out.push(mo.takeRecords().length);
        p.id='b'; mo.observe(p,{attributeOldValue:true});
        mo.observe(p,{attributeFilter:['id']}); p.lang='ignored'; p.id='b';
    "#,
        "0|ok|1|id|true",
    );
}

#[test]
fn options_and_receiver_are_checked_before_registration() {
    check(
        r#"
        const mo = new MutationObserver(()=>{});
        for (const options of [{},{subtree:true},{attributes:false,attributeOldValue:true,childList:true},
            {characterData:false,characterDataOldValue:true,childList:true},{attributes:false,attributeFilter:[]}]){
            try { mo.observe(p,options) } catch(e) {out.push(e.name)}
        }
        try { new MutationObserver(null) } catch(e) {out.push(e.name)}
        try { mo.observe({}, {childList:true}) } catch(e) {out.push(e.name)}
        try { new MutationRecord() } catch(e) {out.push(e.name)}
    "#,
        "TypeError|TypeError|TypeError|TypeError|TypeError|TypeError|TypeError|TypeError",
    );
}

#[test]
fn realm_cap_survives_flood_and_resets_after_take() {
    check(
        r#"
        const mo=new MutationObserver(rs=>out.push(rs.length,rs[0].oldValue));
        mo.observe(p,{attributeOldValue:true});
        for (let i=0;i<65600;i++) p.id=String(i);
        const records=mo.takeRecords();
        out.push(records.length,records[0].oldValue,records[65535].oldValue);
        p.id='final';
    "#,
        "65536|p|65534|1|65599",
    );
}

#[test]
fn reentrant_option_getters_keep_the_old_config_and_can_cancel_another_observer() {
    check(
        r#"
        const first=new MutationObserver(rs=>{
            out.push(rs.map(r=>r.attributeName).join());
            second.disconnect();
        });
        const second=new MutationObserver(()=>out.push('unexpected'));
        first.observe(p,{attributeFilter:['id']});
        second.observe(p,{attributes:true});
        first.observe(p,{get attributeFilter(){p.id='temp';return ['lang']}});
        p.id='ignored';p.lang='fr';
    "#,
        "id,lang",
    );
}

#[test]
fn old_value_budget_is_shared_by_observers_and_recovers_on_disconnect() {
    check(
        r#"
        const a=new MutationObserver(()=>{}), b=new MutationObserver(()=>{});
        a.observe(t,{characterDataOldValue:true}); b.observe(t,{characterDataOldValue:true});
        const data='x'.repeat(8388608);
        for(let i=0;i<12;i++) t.data=data;
        out.push(a.takeRecords().length+b.takeRecords().length);
        a.disconnect();t.data='small';out.push(b.takeRecords()[0].oldValue.length);
    "#,
        "9|8388608",
    );
}

#[test]
fn notify_in_creation_order_even_when_observe_and_changes_are_reversed() {
    check(
        r#"
        const attrs=new MutationObserver(rs=>out.push('attr',rs.length));
        const text=new MutationObserver(rs=>out.push('text',rs.length));
        text.observe(t,{characterData:true});attrs.observe(p,{attributes:true});
        t.data='first';p.id='second';t.data='third';
    "#,
        "attr|1|text|2",
    );
}

#[test]
fn transient_observation_lasts_until_that_observers_turn() {
    check(
        r#"
        const first=new MutationObserver(()=>{out.push('first');t.data='inside'});
        const second=new MutationObserver(rs=>out.push('second',rs.length,rs[0].oldValue));
        second.observe(p,{subtree:true,characterDataOldValue:true});
        first.observe(p,{childList:true});
        t.remove();
        Promise.resolve().then(()=>{out.push('then');t.data='outside'});
    "#,
        "first|second|1|abc|then",
    );
}

#[test]
fn replacing_a_node_with_itself_observes_adoption_then_reinsertion() {
    check(
        r#"
        p.prepend('a'); p.append('b');
        const prev=t.previousSibling,next=t.nextSibling;
        const mo=new MutationObserver(()=>out.push('unexpected'));
        mo.observe(p,{childList:true});
        out.push(p.replaceChild(t,t)===t);
        for(const r of mo.takeRecords()) out.push(r.removedNodes[0]===t,r.addedNodes[0]===t,
            r.previousSibling===prev,r.nextSibling===next);
    "#,
        "true|true|false|true|true|false|true|true|true",
    );
}

#[test]
fn native_character_data_enqueues_before_the_next_promise() {
    check(
        r#"
        const mo=new MutationObserver(rs=>{
            out.push(rs.map(r=>r.type+":"+r.oldValue).join(","));
            if(t.data==="Xbc")t.insertData(1,"!");
        });
        mo.observe(t,{characterData:true,characterDataOldValue:true});
        Promise.resolve().then(()=>out.push("before"));
        t.replaceData(0,1,"X");
        Promise.resolve().then(()=>out.push("after"));
        out.push("sync");
        "#,
        "sync|before|characterData:abc|after|characterData:Xbc",
    );
}

#[test]
fn split_text_queues_the_insertion_before_the_text_change() {
    check(
        r#"
        const mo=new MutationObserver(rs=>{
            out.push(rs.length,rs[0].type,rs[0].target===p,rs[0].addedNodes[0]===tail,
                     rs[1].type,rs[1].target===t,rs[1].oldValue,tail.data,t.data);
        });
        mo.observe(p,{subtree:true,childList:true,characterData:true,characterDataOldValue:true});
        const tail=t.splitText(1);
        Promise.resolve().then(()=>out.push("after"));
        "#,
        "2|childList|true|true|characterData|true|abc|bc|a|after",
    );
}

#[test]
fn adoption_keeps_transient_observers_only_until_delivery() {
    check(
        r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const parent=new MutationObserver(rs=>{
            out.push("source",rs.length,rs[0].removedNodes[0]===p,rs[1].oldValue);
            p.title="callback";
        });
        parent.observe(document.body,{childList:true,subtree:true,attributeOldValue:true});
        const direct=new MutationObserver(rs=>out.push("direct",rs.length,rs[0].oldValue));
        direct.observe(p,{subtree:true,childList:true,attributeOldValue:true});
        doc.adoptNode(p);
        p.title="moved";
        Promise.resolve().then(()=>out.push("promise"));
        "#,
        "source|2|true|old|direct|2|old|promise",
    );
}

#[test]
fn transferred_observers_deduplicate_and_keep_the_old_parent_live() {
    check(
        r#"
        const doc=new DOMParser().parseFromString("<main></main>","text/html");
        const mo=new MutationObserver(()=>out.push("unexpected"));
        mo.observe(document.body,{subtree:true,attributes:true});
        mo.observe(p,{attributeOldValue:true,subtree:true,childList:true});
        doc.adoptNode(p);p.title="other";
        document.body.id="here";
        const r=mo.takeRecords();
        out.push(r.length,r[0].target===p,r[0].oldValue,r[1].target===document.body);
        mo.disconnect();
        p.title="no";document.body.id="no";
        "#,
        "2|true|old|true",
    );
}
