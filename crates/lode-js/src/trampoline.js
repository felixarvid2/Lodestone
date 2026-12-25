(function (take, apply) {
    return function () {
        var p = take();
        if (p === undefined) return;
        // Not with a spread, which a page could see through the iterator of its arrays.
        var f = p.f, a = p.a;
        if (a.length === 0) f();
        else if (a.length === 1) f(a[0]);
        else apply(f, undefined, a);
    };
})
