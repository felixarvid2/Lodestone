// Array.prototype.sort / toSorted and %TypedArray%.prototype.sort / toSorted with a comparator.
// Boa 0.22 sorts with Rust's slice sort, which panics when a comparator is no total order
// (`() => Math.random() - 0.5`, or one that returns a boolean): that ends scripting for the
// page. With a comparator these run a stable merge sort here instead; without one, the
// built-in (a total order) runs. Evaluated on a fresh context, before any page script.
(function () {
    "use strict";
    const typed = Object.getPrototypeOf(Int8Array.prototype);
    const arraySort = Array.prototype.sort, arrayToSorted = Array.prototype.toSorted;
    const taSort = typed.sort, taToSorted = typed.toSorted;
    const taLength = Object.getOwnPropertyDescriptor(typed, "length").get;
    const ObjectC = Object, TypeErrorC = TypeError, RangeErrorC = RangeError;
    const apply = Reflect.apply, trunc = Math.trunc, setPrototypeOf = Object.setPrototypeOf;
    const ArrayPrototype = Array.prototype;
    // Working lists have no prototype, so filling them runs no setter a page put on
    // Array.prototype or Object.prototype.
    function list() { return setPrototypeOf([], null); }
    const MAX_LENGTH = 9007199254740991;
    function zero() { return 0; }
    function check(comparefn) {
        if (comparefn !== undefined && typeof comparefn !== "function") {
            throw new TypeErrorC("The comparison function must be either a function or undefined");
        }
    }
    function toObject(value) {
        if (value === undefined || value === null) {
            throw new TypeErrorC("Array.prototype method called on null or undefined");
        }
        return ObjectC(value);
    }
    function lengthOf(obj) {
        let n = +obj.length;
        if (n !== n || n <= 0) return 0;
        n = trunc(n);
        return n > MAX_LENGTH ? MAX_LENGTH : n;
    }
    function collect(obj, len, skipHoles) {
        const items = list();
        let count = 0;
        for (let k = 0; k < len; k++) {
            if (skipHoles && !(k in obj)) continue;
            items[count++] = obj[k];
        }
        return items;
    }
    // Bottom-up merge sort: stable, and any comparator result is fine.
    function mergeSort(items, compare) {
        const n = items.length;
        let src = items, dst = list();
        for (let width = 1; width < n; width *= 2) {
            for (let lo = 0; lo < n; lo += 2 * width) {
                const mid = lo + width < n ? lo + width : n;
                const hi = lo + 2 * width < n ? lo + 2 * width : n;
                let i = lo, j = mid, k = lo;
                while (i < mid && j < hi) {
                    if (compare(src[j], src[i]) < 0) dst[k++] = src[j++];
                    else dst[k++] = src[i++];
                }
                while (i < mid) dst[k++] = src[i++];
                while (j < hi) dst[k++] = src[j++];
            }
            const t = src;
            src = dst;
            dst = t;
        }
        return src;
    }
    function arrayCompare(comparefn) {
        return function (x, y) {
            if (x === undefined) return y === undefined ? 0 : 1;
            if (y === undefined) return -1;
            const v = +comparefn(x, y);
            return v !== v ? 0 : v;
        };
    }
    function numberCompare(comparefn) {
        return function (x, y) {
            const v = +comparefn(x, y);
            return v !== v ? 0 : v;
        };
    }
    function sortTyped(ta, comparefn) {
        const len = apply(taLength, ta, []);
        const sorted = mergeSort(collect(ta, len, false), numberCompare(comparefn));
        for (let j = 0; j < len; j++) ta[j] = sorted[j];
        return ta;
    }
    return {
        sort(comparefn) {
            check(comparefn);
            if (comparefn === undefined) return apply(arraySort, this, []);
            const obj = toObject(this), len = lengthOf(obj);
            const sorted = mergeSort(collect(obj, len, true), arrayCompare(comparefn));
            let j = 0;
            for (; j < sorted.length; j++) obj[j] = sorted[j];
            for (; j < len; j++) delete obj[j];
            return obj;
        },
        toSorted(comparefn) {
            check(comparefn);
            if (comparefn === undefined) return apply(arrayToSorted, this, []);
            const obj = toObject(this), len = lengthOf(obj);
            if (len > 4294967295) throw new RangeErrorC("Invalid array length");
            const sorted = mergeSort(collect(obj, len, false), arrayCompare(comparefn));
            return setPrototypeOf(sorted, ArrayPrototype);
        },
        typedSort(comparefn) {
            check(comparefn);
            if (comparefn === undefined) return apply(taSort, this, []);
            // The built-in checks the receiver; with every pair equal it leaves the order alone.
            apply(taSort, this, [zero]);
            return sortTyped(this, comparefn);
        },
        typedToSorted(comparefn) {
            check(comparefn);
            if (comparefn === undefined) return apply(taToSorted, this, []);
            // A checked copy of the same type, in the same order, sorted in place.
            return sortTyped(apply(taToSorted, this, [zero]), comparefn);
        },
    };
})
