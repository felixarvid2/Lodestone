//! Model a mixed-document edit as a list operation. Inputs select existing
//! node wrappers, including repeated arguments and equal arena offsets.
use super::{EventLoop, SOURCE_BYTES, STEPS, Value};

const MODEL: &str = r#"
(bytes=>{
    const [mode,...choices]=bytes;
    const make=()=>document.implementation.createHTMLDocument();
    const left=make(),right=make(),target=make(),anchor=target.createComment("anchor");
    target.insertBefore(anchor,target.documentElement);
    const fragment=left.createDocumentFragment();
    fragment.append(left.createComment("in fragment"));
    if(mode&16)fragment.append(left.createElement("i"));
    const pool=[left.documentElement,right.documentElement,left.doctype,right.doctype,
        left.createTextNode("t"),left.createComment("a"),right.createComment("b"),
        fragment,fragment.firstChild,target.documentElement];
    const args=choices.map(i=>pool[i%pool.length]);
    const before=[...target.childNodes], from=[...fragment.childNodes];
    const snapshot=pool.concat(from,before).map(n=>[n,n.ownerDocument,n.parentNode,n.nextSibling]);
    const op=mode%6;
    const added=[];
    let drained=false;
    function move(n){
        const i=added.indexOf(n);
        if(i!==-1)added.splice(i,1);
        added.push(n);
    }
    for(const n of args){
        if(n===fragment){
            if(!drained)for(const child of from)if(!added.includes(child))move(child);
            drained=true;
        }else move(n);
    }
    let final=before.filter(n=>!added.includes(n));
    const at=final.indexOf(anchor);
    if(op===0)final=added;
    else if(op===1)final.push(...added);
    else if(op===2)final.unshift(...added);
    else final.splice(at+(op===4?1:0),op===5?1:0,...added);
    const types=final.map(n=>n.nodeType);
    const count=k=>types.filter(t=>t===k).length;
    const invalid=args.length>1&&args.some(n=>n.nodeType===10)
        ||count(3)>0||count(1)>1||count(10)>1
        ||count(1)>0&&types.indexOf(10)>types.indexOf(1);
    try {
        const receiver=op<3?target:anchor;
        receiver[["replaceChildren","append","prepend","before","after","replaceWith"][op]](...args);
    } catch(e) {
        return invalid&&e.name==="HierarchyRequestError"&&snapshot.every(([n,d,p,s])=>
            n.ownerDocument===d&&n.parentNode===p&&n.nextSibling===s);
    }
    return !invalid&&target.childNodes.length===final.length&&final.every((n,i)=>
        n.ownerDocument===target&&n.parentNode===target&&target.childNodes[i]===n)
        &&(!drained||!fragment.firstChild)&&fragment.ownerDocument===left;
})
"#;

pub(super) fn check(page: &mut EventLoop, data: &[u8]) {
    let bytes = &data[..data.len().min(STEPS)];
    let src = format!("{MODEL}({bytes:?})");
    assert!(src.len() <= SOURCE_BYTES);
    assert_eq!(
        page.run_script_now(&src).unwrap().result,
        Ok(Value::Bool(true)),
        "batch {bytes:?}"
    );
}

#[test]
fn mixed_edits_observe_order_and_preserve_ownership_on_rejection() {
    for mode in 0..6 {
        for [a, b, c] in [
            [0, 5, 0],
            [5, 6, 9],
            [0, 1, 5],
            [8, 7, 7],
            [7, 8, 9],
            [2, 0, 5],
        ] {
            super::fuzz_script(&[12, mode, a, b, c]);
        }
    }
}
