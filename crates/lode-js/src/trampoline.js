(function (take, apply) {
    return function () {
        var p = take();
        if (p === undefined) return;
        // Not with a spread, which a page could see through the iterator of its arrays.
        apply(p.f, p.t, p.a);
    };
})
