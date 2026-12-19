import {one} from "./one.js";
import {two} from "./two.js";
globalThis.calls = (globalThis.calls || 0) + 1;
export default one + two;
