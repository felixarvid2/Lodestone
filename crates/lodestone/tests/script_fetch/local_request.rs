//! A Request can hold local data. Only the transport may decide to send it.
use super::*;

#[test]
fn local_body_readers_and_header_edits_do_not_contact_a_server() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const r=new Request("about:blank",{method:"LaDiDa",body:"x=one+two&x=%2F",
              headers:{"Content-Type":"application/x-www-form-urlencoded","Cookie":"no","Sec-Secret":"no"}});
            const copy=r.clone();
            copy.headers.set("Host","other.test");
            copy.headers.set("X-Name","é");
            copy.headers.append("Origin","https://spoof.test");
            const form=await copy.formData();
            const file=await r.blob();
            console.log(copy.url,copy.method,form.getAll("x").join("|"),file.type,await file.text(),
              copy.headers.get("x-name"),r.headers.has("x-name"),
              ["origin","cookie","host","sec-secret"].every(n=>!copy.headers.has(n)));
          })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(
            result,
            [
                "about:blank LaDiDa one two|/ application/x-www-form-urlencoded x=one+two&x=%2F é false true"
            ]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_construction_rejects_bad_tokens_credentials_and_invalid_options() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          const cases=[
            ["https://user@a.test/"],["https://:p@a.test/"],["javascript:1"],["http://["],
            ["about:blank",{method:"trAce"}],["/",{method:"tRack"}],["/",{method:"connect"}],
            ["/",{method:"bad method"}],["/",{method:""}],["/",{method:"mÉthod"}],
            ["about:blank",{mode:"navigate"}],["/",{credentials:"no"}],["/",{referrerPolicy:"bad"}],
            ["/",{method:"get",body:"x"}],["/",{method:"head",body:""}],
            ["/",{method:"patch",mode:"no-cors"}],["/",{method:"LaDiDa",mode:"no-cors"}],
            ["/",{headers:{"X-Name":"x\0y"}}],["/",{headers:{"X-Name":"x\ny"}}],
            ["/",{headers:{"X-Name":"Ā"}}],["/",{headers:{"X-Name":"a".repeat(65536)}}],
          ];
          console.log(cases.every(args=>{try {new Request(...args)}catch(e){return e instanceof TypeError}return false}),
            new Request("about:blank",{method:"options"}).method);
        "#,
        );
        assert_eq!(result, ["true OPTIONS"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn fetch_rechecks_local_clones_edited_headers_and_overrides_before_sending() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const cases=[
              new Request("about:blank"),new Request("data:text/plain,ok"),new Request("file:///no"),
              new Request("/method",{method:"LaDiDa",body:"x"}),new Request("/method",{method:"OPTIONS"}),
              new Request("/header"),new Request("/header2",{headers:{X:"\u0001"}}),
              new Request("/method2"),new Request("blob:https://a.test/missing",{method:"POST"}),
              new Request("https://b.test/no",{mode:"no-cors",headers:{"X-Test":"private"}})
            ];
            cases[5].headers.set("X-Name","é");
            const errors=[];
            for(const r of cases){
              const copy=r.clone();
              copy.headers.set("X-Other","safe");
              try{await fetch(copy,r===cases[7]?{method:"OTHER"}:{});errors.push("sent")}
              catch(e){errors.push(e.name)}
            }
            console.log(errors.length,errors.every(x=>x==="TypeError"));
          })().catch(e=>console.log("unexpected",e.name,e.message));
        "#,
        );
        assert_eq!(result, ["10 true"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn local_stream_on_a_denied_url_stays_available_to_its_owner() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const stream=new ReadableStream({start(c){c.enqueue(new Uint8Array([79,75]));c.close()}});
            const r=new Request("about:blank",{method:"POST",body:stream,duplex:"half"});
            let error;
            try{await fetch(r)}catch(e){error=e.name}
            console.log(error,r.bodyUsed,r.body.locked,await r.text());
          })().catch(e=>console.log("unexpected",e.name,e.message));
        "#,
        );
        assert_eq!(result, ["TypeError false false OK"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn permitted_override_uses_the_final_method_without_forbidden_headers() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/send", 200, &[], b"ok");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const r=new Request("/send",{method:"custom",body:"local",credentials:"omit"});
            const copy=r.clone();
            copy.headers.set("Proxy-Authorization","no");
            copy.headers.set("Cookie","no");
            copy.headers.set("Content-Length","1");
            copy.headers.set("Host","other.test");
            copy.headers.set("X-Good","yes");
            const response=await fetch(copy,{method:"POST"});
            console.log(await response.text(),await r.text());
          })().catch(e=>console.log(e.name,e.message));
        "#,
        );
        assert_eq!(result, ["ok local"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        let sent = &calls[1];
        assert_eq!(sent.method, Method::Post);
        assert_eq!(sent.body.as_deref(), Some(&b"local"[..]));
        assert_eq!(sent.credentials, CredentialsMode::Omit);
        assert_eq!(sent.headers, [("x-good".to_owned(), "yes".to_owned())]);
    });
}

#[test]
fn valid_local_data_and_clones_cannot_bypass_connect_src() {
    big_stack(|| {
        let (mut v, mock) =
            setup("<meta http-equiv=Content-Security-Policy content=\"connect-src 'none'\">");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const r=new Request("/x",{method:"custom",body:"local"});
            const copy=r.clone();
            copy.headers.set("X-Good","value");
            let error;
            try{await fetch(copy,{method:"POST"})}catch(e){error=e.name}
            console.log(error,await r.text());
          })().catch(e=>console.log("unexpected",e.name,e.message));
        "#,
        );
        assert_eq!(result, ["TypeError local"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn cors_checks_final_headers_before_sending_a_clones_body() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond(
            API,
            200,
            &[ORIGIN, ("Access-Control-Allow-Methods", "PUT")],
            b"",
        );
        let result = run(
            &mut v,
            r#"
          const local=new Request("https://b.test/api",{method:"custom",body:"private"});
          const copy=local.clone();
          copy.headers.set("X-Private","yes");
          fetch(copy,{method:"PUT"}).then(()=>console.log("unexpected"),e=>console.log(e.name));
        "#,
        );
        assert_eq!(result, ["TypeError"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        let pre = &calls[1];
        assert_eq!(pre.method, Method::Options);
        assert_eq!(pre.credentials, CredentialsMode::Omit);
        assert_eq!(
            header(pre, "access-control-request-headers"),
            Some("x-private")
        );
        assert_eq!(header(pre, "x-private"), None);
        assert!(pre.body.is_none());
    });
}

#[test]
fn an_edited_clone_cannot_redirect_past_its_documents_policy() {
    big_stack(|| {
        let (mut v, mock) =
            setup("<meta http-equiv=content-security-policy content=\"connect-src 'self'\">");
        mock.respond("https://a.test/redirect", 303, &[("Location", API)], b"");
        mock.respond(API, 200, &[ORIGIN], b"blocked");
        let result = run(
            &mut v,
            r#"
          const local=new Request("/redirect",{method:"custom",credentials:"omit",body:"x"});
          const copy=local.clone();
          copy.headers.set("Cookie","private");
          copy.headers.set("X-Name","value");
          fetch(copy,{method:"POST"}).then(()=>console.log("unexpected"),e=>console.log(e.name));
        "#,
        );
        assert_eq!(result, ["TypeError"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 2);
        let sent = &calls[1];
        assert_eq!(sent.method, Method::Post);
        assert_eq!(sent.credentials, CredentialsMode::Omit);
        assert_eq!(header(sent, "cookie"), None);
        assert_eq!(header(sent, "x-name"), Some("value"));
    });
}

#[test]
fn request_init_options_are_converted_once_and_survive_clone_and_transfer() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          const reads=[],options={
            get cache(){reads.push("cache");return {toString(){reads.push("text");return "no-cache"}}},
            get priority(){reads.push("priority");return "auto"},
            get redirect(){reads.push("redirect");return "error"},
            get window(){reads.push("window");return null},
            method:"POST",body:"independent"
          };
          const r=new Request("/",options),copy=r.clone();
          const moved=new Request(copy,{cache:"reload",redirect:"manual"});
          const flags=["isReloadNavigation","isHistoryNavigation"];
          const branded=flags.every(k=>{
            try{Object.getOwnPropertyDescriptor(Request.prototype,k).get.call({})}
            catch(e){return e instanceof TypeError}
            return false;
          });
          console.log(reads.join(","),r.cache,r.redirect,copy.cache,copy.redirect,copy.bodyUsed,
            moved.cache,moved.redirect,moved.bodyUsed,branded,
            flags.every(k=>r[k]===false&&copy[k]===false&&moved[k]===false));
        "#,
        );
        assert_eq!(
            result,
            [
                "cache,text,priority,redirect,window no-cache error no-cache error true reload manual false true true"
            ]
        );
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn invalid_options_do_not_consume_a_request_or_reach_the_fetcher() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const r=new Request("/",{method:"POST",body:"ok"});
            const body=r.body;
            const cases=[{window:0},{window:self},{cache:"constructor"},{cache:"only-if-cached"},
              {cache:"only-if-cached",mode:"no-cors"},{priority:"HIGH"},{priority:Symbol()},
              {priority:null},{redirect:"__proto__"},{redirect:"manual "},{cache:"toString"}];
            let failed=0;
            for(const init of cases){
              try{new Request(r,init)}catch(e){if(e instanceof TypeError)failed++}
              try{await fetch(r,init)}catch(e){if(e instanceof TypeError)failed++}
            }
            const marker={};
            let unchanged=false;
            try{new Request(r,{get priority(){throw marker}})}catch(e){unchanged=e===marker}
            console.log(failed,unchanged,r.bodyUsed,r.body===body,body.locked,await r.text());
          })().catch(e=>console.log("unexpected",e.message));
        "#,
        );
        assert_eq!(result, ["22 true false true false ok"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn unsupported_fetch_policies_never_fall_back_to_following_or_sending() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        let result = run(
            &mut v,
            r#"
          (async()=>{
            const only=new Request("/cached",{mode:"same-origin",cache:"only-if-cached"});
            const rejects=[];
            try{new Request(only,{mode:"cors"})}catch(e){rejects.push(e.name)}
            try{await fetch(only.clone())}catch(e){rejects.push(e.name)}
            console.log(only.cache,only.redirect,rejects.join(","));
          })().catch(e=>console.log("unexpected",e.message));
        "#,
        );
        assert_eq!(result, ["only-if-cached follow TypeError,TypeError"]);
        assert_eq!(mock.calls().len(), 1);
    });
}

#[test]
fn redirect_error_loads_the_first_response_but_never_contacts_the_next_hop() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/ok", 200, &[], b"first");
        mock.respond("https://a.test/jump", 307, &[("Location", API)], b"never");
        mock.respond(API, 200, &[ORIGIN], b"never");
        let out = run(
            &mut v,
            r#"
          (async()=>{
            const first=await fetch("/ok",{redirect:"error"});
            const post=new Request("/jump",{redirect:"error",method:"POST",body:"private"});
            const copy=post.clone();
            Object.defineProperty(copy,"redirect",{value:"follow"});
            let error;
            try{await fetch(copy)}catch(e){error=e.name}
            console.log(await first.text(),first.redirected,error,await post.text());
          })().catch(e=>console.log("unexpected",e.message));
        "#,
        );
        assert_eq!(out, ["first false TypeError private"]);
        let calls = mock.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[2].url.as_str(), "https://a.test/jump");
        assert_eq!(calls[2].body.as_deref(), Some(&b"private"[..]));
    });
}

#[test]
fn a_manual_redirect_is_seen_but_not_followed_and_says_nothing_of_its_target() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/ok", 200, &[], b"first");
        mock.respond(
            "https://a.test/jump",
            303,
            &[("Location", "/secret"), ("X-Name", "x")],
            b"never",
        );
        mock.respond("https://a.test/nowhere", 302, &[], b"never");
        mock.respond("https://a.test/secret", 200, &[], b"never");
        mock.respond(API, 302, &[ORIGIN, ("Location", "/c")], b"never");
        mock.respond(
            "https://b.test/closed",
            302,
            &[("Location", "/c")],
            b"never",
        );
        assert!(v.evaluate_script(
            r#"
          (async()=>{
            const show=async(...a)=>{
              try{
                const r=await fetch(...a);
                return [r.type,r.status,r.ok,r.redirected,r.url,r.statusText,[...r.headers].length,
                  r.body===null,await r.clone().text()].join(" ");
              }catch(e){return e.name}
            };
            const redirect="manual";
            console.log(await show("/ok",{redirect}));
            console.log(await show("/jump#here",{redirect,method:"POST",body:"x"}));
            console.log(await show(new Request("/nowhere",{redirect})));
            console.log(await show("https://b.test/api",{redirect}));
            console.log(await show("https://b.test/closed",{redirect}));
            console.log(await show("https://b.test/api",{redirect,mode:"no-cors"}));
            console.log(await show("https://b.test/api",{redirect:"error",mode:"no-cors"}));
          })().catch(e=>console.log("unexpected",e.message));
        "#,
        ));
        let out = wait(&mut v, 7);
        assert_eq!(
            out,
            [
                "basic 200 true false https://a.test/ok OK 0 false first",
                "opaqueredirect 0 false false https://a.test/jump  0 true ",
                "opaqueredirect 0 false false https://a.test/nowhere  0 true ",
                "opaqueredirect 0 false false https://b.test/api  0 true ",
                "TypeError",
                "TypeError",
                "TypeError",
            ]
        );
        let urls: Vec<_> = mock.calls()[1..]
            .iter()
            .map(|c| c.url.to_string())
            .collect();
        assert_eq!(
            urls,
            [
                "https://a.test/ok",
                "https://a.test/jump",
                "https://a.test/nowhere",
                "https://b.test/api",
                "https://b.test/closed"
            ]
        );
    });
}

#[test]
fn redirect_override_changes_only_that_fetch_and_never_relaxes_cors() {
    big_stack(|| {
        let (mut v, mock) = setup("");
        mock.respond("https://a.test/jump", 302, &[("Location", "/ok")], b"");
        mock.respond("https://a.test/ok", 200, &[], b"allowed");
        mock.respond(API, 200, &[], b"secret");
        let out = run(
            &mut v,
            r#"
          (async()=>{
            const r=new Request("/jump",{redirect:"error"});
            const response=await fetch(r,{redirect:"follow"});
            const failures=[];
            try{await fetch(r)}catch(e){failures.push(e.name)}
            try{await fetch("https://b.test/api",{redirect:"error"})}catch(e){failures.push(e.name)}
            console.log(r.redirect,await response.text(),response.redirected,failures.join(","));
          })().catch(e=>console.log("unexpected",e.message));
        "#,
        );
        assert_eq!(out, ["error allowed true TypeError,TypeError"]);
        assert_eq!(mock.calls().len(), 5);
    });
}
