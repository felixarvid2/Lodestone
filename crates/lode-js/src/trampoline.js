(function (take) { return function () { var p = take(); if (p !== undefined) { var f = p.f; f(...p.a); } }; })
