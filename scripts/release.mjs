#!/usr/bin/env node
// Releases InputInSync: asks about the version, dates the changelog, verifies,
// tags and publishes. See docs/RELEASING.md.
//
//   node scripts/release.mjs [--bump | --keep] [--local]
//
// --bump   raise the version by 0.0.1 without asking
// --keep   release the current version without asking
// --local  build and publish from this Mac instead of GitHub Actions

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline/promises";
import { fileURLToPath } from "node:url";

process.chdir(fileURLToPath(new URL("..", import.meta.url)));

const args = new Set(process.argv.slice(2));
const local = args.has("--local");
const run = (command, argv, options = {}) =>
  execFileSync(command, argv, { stdio: "inherit", ...options });
const read = (command, argv) => execFileSync(command, argv, { encoding: "utf8" }).trim();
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

const current = JSON.parse(readFileSync("package.json", "utf8")).version;
const [major, minor, patch] = current.split(".").map(Number);
const next = `${major}.${minor}.${patch + 1}`;

if (read("git", ["branch", "--show-current"]) !== "main") fail("release from main.");
if (read("git", ["status", "--porcelain"])) fail("commit or stash your changes first.");

console.log(`Current version: ${current}`);
let bump;
if (args.has("--bump")) bump = true;
else if (args.has("--keep")) bump = false;
else bump = await ask(`Bump ${current} to ${next}?`);
const version = bump ? next : current;
const tag = `v${version}`;
if (read("git", ["tag", "--list", tag])) {
  fail(`${tag} is already released. Approve a version bump to release again.`);
}

const conf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
if (!conf.plugins?.updater?.pubkey) {
  fail("add the update public key to src-tauri/tauri.conf.json first (docs/RELEASING.md).");
}
const keyFile = join(homedir(), ".tauri", "inputinsync-updater.key");
if (local && !process.env.TAURI_SIGNING_PRIVATE_KEY && !existsSync(keyFile)) {
  fail(`the update signing key is missing (${keyFile}).`);
}

// The same certificate every time, kept in this clone's settings, not in the repository.
let signingIdentity = process.env.APPLE_SIGNING_IDENTITY;
if (local && process.platform === "darwin" && !signingIdentity) {
  try {
    signingIdentity = read("git", ["config", "inputinsync.signingIdentity"]);
  } catch {
    fail("set your certificate name: git config inputinsync.signingIdentity \"<name>\"");
  }
}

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
const publish = local ? "build here and publish" : "push for GitHub Actions to publish";
if (!args.has("--bump") && !args.has("--keep") && !(await ask(`Commit ${tag}, then ${publish}?`))) {
  fail("stopped before committing. The version and changelog edits are left in place.");
}

if (read("git", ["status", "--porcelain"])) {
  run("git", ["commit", "-am", `chore(release): ${tag}`]);
}
run("git", ["tag", tag]);
run("git", ["push", "origin", "main", tag]);

if (!local) {
  console.log(`${tag} pushed. GitHub Actions builds and publishes it.`);
  process.exit(0);
}

const env = { ...process.env };
if (process.platform === "darwin") env.APPLE_SIGNING_IDENTITY ??= signingIdentity;
env.TAURI_SIGNING_PRIVATE_KEY ??= keyFile;
env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ??= "";
// Keep this computer's folder names out of the published binaries.
env.RUSTFLAGS = [env.RUSTFLAGS, `--remap-path-prefix=${homedir()}=/build`].filter(Boolean).join(" ");
run(
  "npx",
  ["tauri", "build", "--bundles", "app,dmg", "--config", '{"bundle":{"createUpdaterArtifacts":true}}'],
  { env },
);

const bundle = "target/release/bundle";
const arch = process.arch === "arm64" ? "aarch64" : "x64";
const out = mkdtempSync(join(tmpdir(), "inputinsync-release-"));
mkdirSync(out, { recursive: true });
const archive = join(out, `InputInSync_${version}_${arch}.app.tar.gz`);
run("cp", [join(bundle, "macos", "InputInSync.app.tar.gz"), archive]);
const slug = conf.plugins.updater.endpoints[0].match(/github\.com\/([^/]+\/[^/]+)\//)[1];
const section = readFileSync("CHANGELOG.md", "utf8").split(`## [${version}]`)[1];
const body = section.slice(section.indexOf("\n")).split(/^## \[/m)[0].trim();
const latest = join(out, "latest.json");
writeFileSync(
  latest,
  JSON.stringify(
    {
      version,
      notes: body,
      pub_date: new Date().toISOString(),
      platforms: {
        [`darwin-${arch === "x64" ? "x86_64" : arch}`]: {
          signature: readFileSync(join(bundle, "macos", "InputInSync.app.tar.gz.sig"), "utf8"),
          url: `https://github.com/${slug}/releases/download/${tag}/InputInSync_${version}_${arch}.app.tar.gz`,
        },
      },
    },
    null,
    2,
  ),
);
const dmg = join(bundle, "dmg", `InputInSync_${version}_${arch}.dmg`);
run("gh", ["release", "create", tag, archive, latest, dmg, "--title", `InputInSync ${tag}`, "--notes", body]);
console.log(`${tag} published. Install it with: bash scripts/install-macos.sh`);
