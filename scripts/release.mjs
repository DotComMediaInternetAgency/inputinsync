#!/usr/bin/env node
// Releases InputInSync from this computer. Nothing is built on GitHub.
// See docs/RELEASING.md.
//
//   node scripts/release.mjs [--bump | --keep]
//
// --bump   raise the version by 0.0.1 without asking
// --keep   release the current version without asking
//
// If the current version is already published, the script overwrites this
// computer's assets in that release unless --bump was requested.

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline/promises";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
process.chdir(root);

const args = new Set(process.argv.slice(2));
const windows = process.platform === "win32";
if (!windows && process.platform !== "darwin") {
  console.error("release: run this on macOS or Windows.");
  process.exit(1);
}
// npm and npx are command files on Windows, which need a shell.
const shell = (command) => windows && (command === "npm" || command === "npx");
const run = (command, argv, options = {}) =>
  execFileSync(command, argv, { stdio: "inherit", shell: shell(command), ...options });
const read = (command, argv) => execFileSync(command, argv, { encoding: "utf8" }).trim();
const attempt = (command, argv) => {
  try {
    return execFileSync(command, argv, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch {
    return null;
  }
};
const fail = (message) => {
  console.error(`release: ${message}`);
  process.exit(1);
};

async function ask(question) {
  if (!process.stdin.isTTY) fail(`${question} Answer with --bump or --keep.`);
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`${question} [y/N] `);
  rl.close();
  return /^y(es)?$/i.test(answer.trim());
}

if (read("git", ["branch", "--show-current"]) !== "main") fail("release from main.");
if (read("git", ["status", "--porcelain"])) fail("commit or stash your changes first.");
run("git", ["fetch", "--quiet", "--force", "--tags", "origin"]);

const conf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
if (!conf.plugins?.updater?.pubkey) {
  fail("add the update public key to src-tauri/tauri.conf.json first (docs/RELEASING.md).");
}
const slug = conf.plugins.updater.endpoints[0].match(/github\.com\/([^/]+\/[^/]+)\//)[1];
const configuredKeyFile = process.env.TAURI_SIGNING_PRIVATE_KEY || attempt("git", ["config", "inputinsync.signingKeyFile"]);
const keyFile = configuredKeyFile || join(homedir(), ".tauri", "inputinsync-updater.key");
if (!process.env.TAURI_SIGNING_PRIVATE_KEY && !existsSync(keyFile)) {
  fail(`the update signing key is missing (${keyFile}).`);
}
// The key's passphrase comes from the environment, or from a private file named
// in this clone's settings. It is never written to the repository or printed.
let passphrase = process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
if (passphrase === undefined) {
  const file = attempt("git", ["config", "inputinsync.signingPassphraseFile"]);
  if (!file || !existsSync(file)) {
    fail('name the passphrase file: git config inputinsync.signingPassphraseFile "<path>"');
  }
  passphrase = readFileSync(file, "utf8").replace(/[\r\n]+$/, "");
}
// The same certificate every time, kept in this clone's settings, not in the repository.
let signingIdentity = process.env.APPLE_SIGNING_IDENTITY;
if (!windows && !signingIdentity) {
  signingIdentity = attempt("git", ["config", "inputinsync.signingIdentity"]);
  if (!signingIdentity) {
    fail('set your certificate name: git config inputinsync.signingIdentity "<name>"');
  }
}

const arch = process.arch === "arm64" ? "aarch64" : "x86_64";
const platform = `${windows ? "windows" : "darwin"}-${arch}`;
const publishedAssets = (tag) => {
  const json = attempt("gh", ["release", "view", tag, "--repo", slug, "--json", "assets"]);
  return json === null ? null : JSON.parse(json).assets.map((a) => a.name);
};
// Installer names carry the platform, so they show what a release already has.
const mine = (name) =>
  windows ? name.endsWith("-setup.exe") : name.endsWith(".dmg") && name.includes(`_${process.arch === "arm64" ? "aarch64" : "x64"}`);

const current = JSON.parse(readFileSync("package.json", "utf8")).version;
const [major, minor, patch] = current.split(".").map(Number);
const next = `${major}.${minor}.${patch + 1}`;
const released = publishedAssets(`v${current}`);
const overwrite = released !== null && !args.has("--bump");

console.log(`Current version: ${current}`);
let version = current;
let bump = false;
if (overwrite) {
  console.log(`v${current} already exists; rebuilding and overwriting this computer's release assets.`);
} else {
  if (args.has("--bump")) bump = true;
  else if (!args.has("--keep")) bump = await ask(`Bump ${current} to ${next}?`);
  version = bump ? next : current;
}
const tag = `v${version}`;
if (!overwrite && publishedAssets(tag) !== null) {
  fail(`${tag} is already released. Use its existing release to add or replace this platform, or approve --bump.`);
}

if (!overwrite) {
  // The notes under [Unreleased] become this version's section.
  const changelog = readFileSync("CHANGELOG.md", "utf8");
  const heading = "## [Unreleased]";
  const start = changelog.indexOf(heading);
  if (start < 0) fail("CHANGELOG.md needs an [Unreleased] section.");
  const after = changelog.slice(start + heading.length);
  const end = after.search(/^## \[/m);
  const notes = (end < 0 ? after : after.slice(0, end)).trim();
  const dated = changelog.includes(`## [${version}]`);
  if (!notes && !dated) fail("write the changes under [Unreleased] in CHANGELOG.md first.");
  if (notes && dated) fail(`CHANGELOG.md already has ${version}; move the new notes into it.`);

  run("npm", ["run", "verify:prebuild"]);

  if (bump) {
    run("npm", ["version", version, "--no-git-tag-version", "--allow-same-version"]);
    const replace = (file, pattern, value) => {
      const text = readFileSync(file, "utf8");
      if (!pattern.test(text)) fail(`no version found in ${file}.`);
      writeFileSync(file, text.replace(pattern, value));
    };
    replace("src-tauri/tauri.conf.json", /"version": "[^"]+"/, `"version": "${version}"`);
    replace("Cargo.toml", /^version = "[^"]+"/m, `version = "${version}"`);
    run("cargo", ["update", "--workspace", "--offline"]);
  }
  if (!dated) {
    const today = new Date().toISOString().slice(0, 10);
    writeFileSync(
      "CHANGELOG.md",
      changelog.replace(heading, `${heading}\n\n## [${version}] - ${today}`),
    );
  }

  console.log(read("git", ["status", "--short"]));
  if (!args.has("--bump") && !args.has("--keep") && !(await ask(`Commit ${tag}, build and publish?`))) {
    fail("stopped before committing. The version and changelog edits are left in place.");
  }
  if (read("git", ["status", "--porcelain"])) {
    run("git", ["commit", "-am", `chore(release): ${tag}`]);
  }
  if (!read("git", ["tag", "--list", tag])) run("git", ["tag", tag]);
  else if (read("git", ["rev-parse", `${tag}^{commit}`]) !== read("git", ["rev-parse", "HEAD"])) {
    fail(`the unpublished tag ${tag} points at another commit; delete it first.`);
  }
  run("git", ["push", "origin", "main", tag]);
}

// Build the tagged source from a shared folder: the app records the folder it
// was built in, which must not name this computer's user.
const source = join(windows ? "C:\\Users\\Public" : "/Users/Shared", "inputinsync-build");
if (!existsSync(source)) run("git", ["clone", "--quiet", "--no-hardlinks", root, source]);
run("git", ["-C", source, "fetch", "--quiet", "--force", "--tags", root]);
run("git", ["-C", source, "checkout", "--quiet", "--force", "--detach", tag]);
delete process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
run("npm", ["ci"], { cwd: source });

const env = { ...process.env };
if (!windows) env.APPLE_SIGNING_IDENTITY = signingIdentity;
env.TAURI_SIGNING_PRIVATE_KEY ??= keyFile;
env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD = passphrase;
env.CARGO_ENCODED_RUSTFLAGS = `--remap-path-prefix=${homedir()}=/build`;
// A compiler cache such as sccache does not see the configuration and interface
// files built into the app, and can hand back a stale one.
env.RUSTC_WRAPPER = "";
const out = mkdtempSync(join(tmpdir(), "inputinsync-release-"));
const config = join(out, "updater.json");
writeFileSync(config, JSON.stringify({ bundle: { createUpdaterArtifacts: true } }));
// Cargo can reuse an app compiled with an older configuration or interface.
run("cargo", ["clean", "--release", "-p", "inputinsync"], { cwd: source });
run(
  "npx",
  ["tauri", "build", "--bundles", windows ? "nsis" : "app,dmg", "--config", config],
  { cwd: source, env },
);

const bundle = join(source, "target", "release", "bundle");
const short = arch === "aarch64" ? "aarch64" : "x64";
// Installed apps trust only the key compiled into them, so check it before publishing.
const binary = windows
  ? join(source, "target", "release", "inputinsync.exe")
  : join(bundle, "macos", "InputInSync.app", "Contents", "MacOS", "inputinsync");
if (!readFileSync(binary).includes(conf.plugins.updater.pubkey)) {
  fail("the built app does not contain the current update key; nothing was published.");
}
let update; // The file installed apps download.
const files = [];
if (windows) {
  update = join(bundle, "nsis", `InputInSync_${version}_${short}-setup.exe`);
} else {
  update = join(out, `InputInSync_${version}_${short}.app.tar.gz`);
  copyFileSync(join(bundle, "macos", "InputInSync.app.tar.gz"), update);
  files.push(join(bundle, "dmg", `InputInSync_${version}_${short}.dmg`));
}
const signature = readFileSync(
  windows ? `${update}.sig` : join(bundle, "macos", "InputInSync.app.tar.gz.sig"),
  "utf8",
);
files.push(update);

const section = readFileSync(join(source, "CHANGELOG.md"), "utf8").split(`## [${version}]`)[1];
const body = section.slice(section.indexOf("\n")).split(/^## \[/m)[0].trim();

let feed = { version, notes: body, pub_date: new Date().toISOString(), platforms: {} };
if (overwrite && released.includes("latest.json")) {
  run("gh", ["release", "download", tag, "--repo", slug, "--pattern", "latest.json", "--dir", out]);
  feed = JSON.parse(readFileSync(join(out, "latest.json"), "utf8"));
}
const name = update.split(/[\\/]/).pop();
feed.platforms[platform] = {
  signature,
  url: `https://github.com/${slug}/releases/download/${tag}/${name}`,
};
const latest = join(out, "latest.json");
writeFileSync(latest, JSON.stringify(feed, null, 2));
files.push(latest);

if (overwrite) {
  const old = publishedAssets(tag) || [];
  const replace = old.filter((asset) => mine(asset) || asset === "latest.json");
  for (const asset of replace) {
    run("gh", ["release", "delete-asset", tag, asset, "--repo", slug, "--yes"]);
  }
  run("gh", ["release", "upload", tag, ...files, "--repo", slug, "--clobber"]);
} else {
  const notesFile = join(out, "notes.md");
  writeFileSync(notesFile, body);
  run("gh", ["release", "create", tag, ...files, "--repo", slug, "--title", `InputInSync ${tag}`, "--notes-file", notesFile]);
}
console.log(`${tag} published for ${platform}.`);
if (!windows) console.log(`Installer: ${join(bundle, "macos", "InputInSync.app")}`);
