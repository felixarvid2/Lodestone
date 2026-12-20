// Served by wptrunner as /resources/testharnessreport.js, before load.
// Capture completion even if the Classic client arrives after a synchronous test.
setup({output: false});
window.__lodeReport = new Promise(resolve => {
  add_completion_callback((tests, harness) => {
    resolve([harness.status, harness.message, harness.stack,
      tests.map(t => [t.name, t.status, t.message, t.stack])]);
  });
});
