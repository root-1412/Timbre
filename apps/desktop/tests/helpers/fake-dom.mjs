// Shared minimal DOM shim for frontend view tests.

export class FakeNode {
  constructor(tag) {
    this.tagName = tag;
    this.children = [];
    this.attributes = {};
    this.dataset = {};
    this.className = "";
    this.textContent = "";
    this.value = "";
    this.disabled = false;
    this.checked = false;
    this.hidden = false;
    this.clientWidth = 600;
    this.width = 0;
    this.height = 0;
    this.style = { width: "", setProperty() {}, removeProperty() {} };
    this.classList = { toggle() {}, add() {}, remove() {} };
  }

  append(...nodes) {
    for (const node of nodes.flat()) {
      if (node === null || node === undefined || node === false) continue;
      if (node instanceof FakeNode || node instanceof FakeText) this.children.push(node);
      else this.children.push(new FakeText(String(node)));
    }
  }

  replaceChildren(...nodes) {
    this.children = [];
    this.append(...nodes);
  }

  contains(node) {
    if (this === node) return true;
    return this.children.some((child) => child instanceof FakeNode && child.contains(node));
  }

  addEventListener() {}
  removeEventListener() {}
  querySelectorAll() {
    return [];
  }

  setAttribute(name, value) {
    const text = String(value);
    this.attributes[name] = text;
    if (name === "value") this.value = text;
    if (name.startsWith("data-")) {
      const key = name
        .slice(5)
        .replace(/-([a-z])/g, (_, character) => character.toUpperCase());
      this.dataset[key] = text;
    }
  }

  getContext() {
    return {
      setTransform() {},
      clearRect() {},
      fillRect() {},
      beginPath() {},
      moveTo() {},
      lineTo() {},
      stroke() {},
      fillText() {},
      fillStyle: "",
      strokeStyle: "",
      lineWidth: 1,
      globalAlpha: 1,
      font: "",
    };
  }
}

export class FakeText {
  constructor(text) {
    this.textContent = text;
  }
}

export function installFakeDom() {
  globalThis.Node = FakeNode;
  globalThis.document = {
    documentElement: new FakeNode("html"),
    createElement: (tag) => new FakeNode(tag),
    createTextNode: (text) => new FakeText(text),
    getElementById: () => null,
    querySelectorAll: () => [],
    dispatchEvent() {},
  };
  globalThis.getComputedStyle = () => ({ getPropertyValue: () => "#2a4036" });
  globalThis.window = {
    location: { search: "", href: "http://localhost:1420/" },
    devicePixelRatio: 1,
    addEventListener() {},
    removeEventListener() {},
    dispatchEvent() {},
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    history: { replaceState() {} },
  };
}

export function findByClass(node, className) {
  if (!(node instanceof FakeNode)) return null;
  if (String(node.className).split(/\s+/).includes(className)) return node;
  for (const child of node.children) {
    const found = findByClass(child, className);
    if (found) return found;
  }
  return null;
}

export function countByClass(node, className) {
  if (!(node instanceof FakeNode)) return 0;
  let total = String(node.className).split(/\s+/).includes(className) ? 1 : 0;
  for (const child of node.children) total += countByClass(child, className);
  return total;
}

export function collectByClass(node, className) {
  const found = [];
  if (!(node instanceof FakeNode)) return found;
  if (String(node.className).split(/\s+/).includes(className)) found.push(node);
  for (const child of node.children) found.push(...collectByClass(child, className));
  return found;
}

export function nodeText(node) {
  if (node instanceof FakeText) return node.textContent;
  if (!(node instanceof FakeNode)) return String(node ?? "");
  return node.children.map(nodeText).join("");
}

export function findButton(node, text) {
  if (!(node instanceof FakeNode)) return null;
  if (node.tagName === "button" && nodeText(node) === text) return node;
  for (const child of node.children) {
    const found = findButton(child, text);
    if (found) return found;
  }
  return null;
}

export function findByTag(node, tagName) {
  const found = [];
  if (!(node instanceof FakeNode)) return found;
  if (node.tagName === tagName) found.push(node);
  for (const child of node.children) found.push(...findByTag(child, tagName));
  return found;
}
