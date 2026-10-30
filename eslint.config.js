import { builtinModules } from "node:module";
import comments from "@eslint-community/eslint-plugin-eslint-comments";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

const node = [...builtinModules, ...builtinModules.map((name) => `node:${name}`)];

const notNode = { paths: [...node, "electron"], message: "renderer code has no Node or Electron" };
const notUi = { paths: ["@dither/ui", "react", "react-dom"], message: "the client library has no UI" };
const onlyPipeline = { paths: ["marked", "remend", "shiki"], message: "only the rendering pipeline" };
const onlyHtmlEntry = { paths: ["dompurify"], message: "only the HTML entry module" };
const onlyList = { patterns: ["@tanstack/*-virtual"], message: "only the list component" };
const onlyConnection = { paths: ["node:net", "net"], message: "only main/connection/ connects to the core" };
const onlyUpdate = { paths: ["electron-updater"], message: "only main/update/ updates the app" };
const mainOnly = {
  regex: "^(?!electron$|node:|@dither/ui/shell$|\\.)",
  message: "Electron, Node built-ins and the shared shell data only",
};
const updateOnly = { regex: "^(?!electron$|electron-updater$|node:|@dither/ui/shell$|\\.)", message: mainOnly.message };

function restricted(...groups) {
  return [
    "error",
    {
      paths: groups.flatMap((g) => (g.paths ?? []).map((name) => ({ name, message: g.message }))),
      patterns: groups.flatMap((g) => [
        ...(g.patterns ?? []).map((p) => ({ group: [p], message: g.message })),
        ...(g.regex === undefined ? [] : [{ regex: g.regex, message: g.message }]),
      ]),
    },
  ];
}

const html = "HTML enters the DOM only through the HTML entry module";

export default tseslint.config(
  { ignores: ["**/node_modules/**", "**/dist/**", "target/**", "**/target/**"] },
  { linterOptions: { reportUnusedDisableDirectives: "error" } },
  ...tseslint.configs.strictTypeChecked,
  {
    languageOptions: { parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } },
    plugins: { "@eslint-community/eslint-comments": comments, "react-hooks": reactHooks },
    rules: {
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-misused-promises": "error",
      "@typescript-eslint/switch-exhaustiveness-check": "error",
      "@typescript-eslint/ban-ts-comment": ["error", { "ts-expect-error": "allow-with-description" }],
      "@eslint-community/eslint-comments/require-description": "error",
      "@eslint-community/eslint-comments/no-unlimited-disable": "error",
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "error",
      "no-eval": "error",
      "no-new-func": "error",
      "no-console": "error",
      "no-restricted-properties": [
        "error",
        { property: "innerHTML", message: html },
        { property: "outerHTML", message: html },
        { property: "insertAdjacentHTML", message: html },
        { object: "document", property: "write", message: html },
        { object: "document", property: "writeln", message: html },
        { object: "crypto", property: "subtle", message: "WebCrypto only in the Web transport" },
      ],
      "no-restricted-syntax": [
        "error",
        { selector: "JSXAttribute[name.name='dangerouslySetInnerHTML']", message: html },
      ],
      "no-restricted-imports": restricted(onlyPipeline, onlyHtmlEntry, onlyList),
    },
  },
  {
    files: ["packages/client/**"],
    rules: { "no-restricted-imports": restricted(notUi, notNode, onlyPipeline, onlyHtmlEntry, onlyList) },
  },
  {
    files: ["packages/client/src/transport/web/**"],
    rules: { "no-restricted-properties": "off" },
  },
  {
    files: ["apps/desktop/src/renderer/**", "apps/web/src/**", "packages/ui/src/**", "packages/render/src/**"],
    rules: { "no-restricted-imports": restricted(notNode, onlyPipeline, onlyHtmlEntry, onlyList) },
  },
  {
    files: ["packages/render/src/**"],
    rules: { "no-restricted-imports": restricted(notNode, onlyHtmlEntry, onlyList) },
  },
  {
    files: ["packages/ui/src/html/**"],
    rules: {
      "no-restricted-imports": restricted(notNode, onlyPipeline, onlyList),
      "no-restricted-properties": "off",
      "no-restricted-syntax": "off",
    },
  },
  {
    files: ["packages/ui/src/list/**"],
    rules: { "no-restricted-imports": restricted(notNode, onlyPipeline, onlyHtmlEntry) },
  },
  {
    files: ["apps/desktop/src/main/**"],
    rules: { "no-restricted-imports": restricted(mainOnly, onlyConnection, onlyUpdate) },
  },
  {
    files: ["apps/desktop/src/main/connection/**"],
    rules: { "no-restricted-imports": restricted(mainOnly, onlyUpdate) },
  },
  {
    files: ["apps/desktop/src/main/update/**"],
    rules: { "no-restricted-imports": restricted(updateOnly, onlyConnection) },
  },
  {
    files: ["**/test/**"],
    rules: { "no-console": "off" },
  },
  {
    files: ["*.js", "*.ts"],
    ...tseslint.configs.disableTypeChecked,
  },
);
