// Runs an exported site's own scripts under Node with just enough of a page to unlock it.
// node unlock-harness.cjs <folder or html file> <password>
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const [target, password] = process.argv.slice(2);
const folder = fs.statSync(target).isDirectory();
const html = fs.readFileSync(folder ? path.join(target, "index.html") : target, "utf8");
const element = () => ({
  textContent: "",
  attributes: {},
  setAttribute(name, value) {
    this.attributes[name] = value;
  },
});
let submit;
const button = element();
const form = {
  ...element(),
  addEventListener: (_type, listener) => (submit = listener),
  querySelector: () => button,
};
const nodes = {
  "#site-unlock": form,
  "#site-password": element(),
  "#site-unlock-error": element(),
  "#root": element(),
};
const data = /<script id="workspace-data" type="application\/json">([\s\S]*?)<\/script>/.exec(html);
if (data) nodes["#workspace-data"] = { textContent: data[1] };
const added = [];
const context = {
  window: {},
  document: {
    title: "",
    documentElement: {},
    head: { append: (node) => added.push(node) },
    querySelector: (selector) => nodes[selector] ?? null,
    createElement: element,
  },
  crypto: globalThis.crypto,
  TextEncoder,
  TextDecoder,
  Uint8Array,
  atob,
};
vm.createContext(context);
const scripts = folder
  ? ["workspace.js", "site.js"].map((name) =>
      fs.readFileSync(path.join(target, "hibi-assets", name), "utf8"),
    )
  : [/<script>([\s\S]*?)<\/script>/.exec(html)[1]];
for (const script of scripts) vm.runInContext(script, context);
nodes["#site-password"].value = password;
submit({ preventDefault() {} }).then(() => {
  console.log(
    JSON.stringify({
      error: nodes["#site-unlock-error"].textContent,
      title: context.document.title,
      html: nodes["#root"].innerHTML ?? "",
      css: added.map((node) => node.textContent).join(""),
    }),
  );
});
