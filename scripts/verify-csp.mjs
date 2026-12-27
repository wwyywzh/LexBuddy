import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const rootDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const mdxSandboxPath = path.join(rootDir, "src/components/MdxSandbox.tsx");
const tauriConfPath = path.join(rootDir, "src-tauri/tauri.conf.json");

const mdxSource = fs.readFileSync(mdxSandboxPath, "utf8");
const scriptMatch = mdxSource.match(/const SANDBOX_BRIDGE_SCRIPT = (`[\s\S]*?`);/);
const hashMatch = mdxSource.match(/const SANDBOX_BRIDGE_SHA256 = "([^"]+)";/);

if (!scriptMatch || !hashMatch) {
  console.error("Failed to locate SANDBOX_BRIDGE_SCRIPT or SANDBOX_BRIDGE_SHA256 in src/components/MdxSandbox.tsx");
  process.exit(1);
}

const transpiled = ts.transpileModule(scriptMatch[1], {
  compilerOptions: { target: ts.ScriptTarget.ES2021 },
}).outputText;

// Evaluate the standalone string literal expression without executing the bridge script itself.
const bridgeScript = new Function(`return ${transpiled.replace(/;\s*$/, "")};`)();
if (typeof bridgeScript !== "string" || !bridgeScript.length) {
  console.error("SANDBOX_BRIDGE_SCRIPT did not evaluate to a non-empty string");
  process.exit(1);
}

const expectedSha256 =
  "sha256-" + crypto.createHash("sha256").update(bridgeScript, "utf8").digest("base64");

if (hashMatch[1] !== expectedSha256) {
  console.error(
    `SANDBOX_BRIDGE_SHA256 mismatch in src/components/MdxSandbox.tsx:\n  found:    ${hashMatch[1]}\n  expected: ${expectedSha256}`,
  );
  process.exit(1);
}

const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, "utf8"));
const csp = tauriConf?.app?.security?.csp ?? "";
if (!csp.includes(`'${expectedSha256}'`)) {
  console.error(
    `src-tauri/tauri.conf.json app.security.csp does not contain '${expectedSha256}'`,
  );
  process.exit(1);
}

console.log(`CSP bridge hash verified: ${expectedSha256}`);
