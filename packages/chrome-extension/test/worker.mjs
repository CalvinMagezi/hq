// Runs the service worker's files in one context, as Chrome's importScripts would.
import fs from "node:fs";
import vm from "node:vm";

const read = (name) => fs.readFileSync(new URL(`../${name}`, import.meta.url), "utf8");

export function runWorker(context) {
  vm.createContext(context);
  context.importScripts = (...names) => names.forEach((n) => vm.runInContext(read(n), context));
  vm.runInContext(read("background.js"), context);
  return context;
}
