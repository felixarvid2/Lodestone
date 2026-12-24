(function(begin, finish, dispatch) {
    "use strict";
    return function requestSubmit() {
        const button = arguments[0];
        if (begin(this, button) && dispatch()) finish(this, button);
    };
})
