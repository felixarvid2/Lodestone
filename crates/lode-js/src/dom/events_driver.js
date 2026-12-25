(function (begin, step, end, report, reported, takeHost, settle, evaluate) {
  var call = Function.prototype.call.bind(Function.prototype.call);
  function run(target, event) {
    var s = begin(target, event), r;
    if (typeof s === 'function') return call(s, target, event);
    if (!s) return end(event);
    for (;;) {
      s = step(r);
      if (s === undefined) break;
      r = undefined;
      try {
        var f = s[0];
        if (s[2] === 3) throw f;
        if (s[2] === 1) {
          f = f.handleEvent;
          if (typeof f !== 'function') {
            throw new TypeError('the event listener object has no callable handleEvent');
          }
          settle(f, event);
        }
        if (s[2] === 2) {
          // Window.onerror is the one handler where returning true cancels.
          r = call(f,s[1],event.message,event.filename,event.lineno,event.colno,event.error) !== true;
        } else {
          r = call(f, s[1], event);
        }
      } catch (e) {
        // The ErrorEvent of the exception, dispatched here so its listeners run in bytecode.
        var p = report(e, event);
        if (p !== undefined) {
          var ok = true;
          try { ok = run(p[0], p[1]); } catch (_) {}
          reported(ok);
        }
      }
    }
    return end(event);
  }
  Object.defineProperty(globalThis,'reportError',{__proto__:null,configurable:true,writable:true,value:function reportError(e) {
    if (!arguments.length) throw new TypeError('Expected an error');
    var p=report(e);
    if(p!==undefined){
        var ok=true;
        try { ok=run(p[0],p[1]); } finally { reported(ok); }
    }
  }});
  // A script that script inserted. Its exception is reported, and the insertion goes on.
  function inserted() {
    try { evaluate(); } catch (e) {
      var p = report(e);
      if (p !== undefined) {
        var ok = true;
        try { ok = run(p[0], p[1]); } catch (_) {}
        reported(ok);
      }
    }
  }
  return [
    function dispatchEvent(event) { return run(this, event); },
    function () {
        var p = takeHost();
        if (p === undefined) return;
        if(p[1].type==='submit')__lodeSubmitEvent(p[1]);
        if (run(p[0],p[1])) {
            return __lodeLayerDefault(p[0],p[1]);
        }
        return false;
    },
    inserted
  ];
})
