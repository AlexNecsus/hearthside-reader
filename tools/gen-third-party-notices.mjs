#!/usr/bin/env node
// Generates src-tauri/THIRD_PARTY_NOTICES.txt — the third-party license
// notices shipped with the Hearthside Reader installer.
//
// Node.js built-ins only. The Rust crate list comes from `cargo metadata`
// for the target the installer is built for (x86_64-pc-windows-msvc),
// restricted to the normal (non-build, non-dev, non-proc-macro) dependency
// closure of the `hearthside` package — i.e. exactly the crates linked into
// the executable. For every crate the generated file records name, version,
// declared SPDX license expression, repository and the full text of the
// license files shipped in the crate directory (LICENSE*, COPYING*, NOTICE*,
// plus `package.license_file` when the manifest names one). Crates sharing an
// identical set of license texts are grouped.
//
// Some upstream packages ship no license file at all. For those, the
// checked-in overrides under tools/third-party-licenses/<crate>-<version>/
// supply the upstream text, each with a SOURCE file naming the exact
// tag/commit-pinned URL it came from. Generation fails if any crate in the
// closure has neither a shipped license file nor an override: no component
// may be listed with only its SPDX expression.
//
// It also appends the notices for the non-Rust components: PDFium and the
// libraries compiled into pdfium.dll (fetched into src-tauri/pdfium/ by
// tools/fetch-pdfium.sh), the vendored StPageFlip fork, the Press Start 2P
// font, and SQLite.
//
// Usage:
//   node tools/gen-third-party-notices.mjs          # rewrite the notices file
//   node tools/gen-third-party-notices.mjs --check  # fail if it is out of date
//
// The output is deterministic: everything is sorted, and line endings are
// normalised to LF. `--check` compares against the committed file after
// normalising line endings, so a CRLF checkout does not produce false alarms.

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(HERE, '..');
const MANIFEST = path.join(REPO_ROOT, 'src-tauri', 'Cargo.toml');
const OUTPUT = path.join(REPO_ROOT, 'src-tauri', 'THIRD_PARTY_NOTICES.txt');
const PDFIUM_DIR = path.join(REPO_ROOT, 'src-tauri', 'pdfium');
const PDFIUM_LICENSES_DIR = path.join(PDFIUM_DIR, 'licenses');
const OVERRIDES_DIR = path.join(REPO_ROOT, 'tools', 'third-party-licenses');
const STPAGEFLIP_LICENSE = path.join(REPO_ROOT, 'src', 'vendor', 'LICENSE.StPageFlip');
const FONT_OFL = path.join(REPO_ROOT, 'src', 'assets', 'fonts', 'OFL.txt');

const WINDOWS_TARGET = 'x86_64-pc-windows-msvc';
const ROOT_PACKAGE = 'hearthside';

const RULE = '='.repeat(78);
const SUBRULE = '-'.repeat(78);

// Display names for the license files compiled into pdfium.dll. Unknown
// files fall back to their file name so a new upstream component is never
// silently dropped.
const PDFIUM_COMPONENTS = {
  'pdfium.txt': 'PDFium',
  'freetype.txt': 'FreeType',
  'icu.txt': 'ICU (International Components for Unicode)',
  'libjpeg_turbo.md': 'libjpeg-turbo (README license section)',
  'libjpeg_turbo.ijg': 'libjpeg-turbo (IJG license)',
  'abseil.txt': 'Abseil',
  'harfbuzz.txt': 'HarfBuzz',
  'lcms.txt': 'Little CMS',
  'libopenjpeg.txt': 'OpenJPEG',
  'libpng.txt': 'libpng',
  'zlib.txt': 'zlib',
  'agg23.txt': 'Anti-Grain Geometry (AGG 2.3)',
  'fast_float.txt': 'fast_float',
  'highway.txt': 'Google Highway',
  'simdutf.txt': 'simdutf',
  'llvm-libc.txt': 'LLVM libc',
  'dragonbox-Apache2-LLVM.txt': 'Dragonbox (Apache-2.0 with LLVM exception)',
  'dragonbox-Boost.txt': 'Dragonbox (Boost Software License)',
};

function fail(message) {
  console.error(`gen-third-party-notices: ${message}`);
  process.exit(1);
}

/** Normalise line endings; license texts are otherwise kept verbatim. */
function normalizeText(text) {
  return text.replace(/^﻿/, '').replace(/\r\n?/g, '\n');
}

/** Text with exactly one trailing newline. */
function block(text) {
  return `${normalizeText(text).replace(/\n+$/, '')}\n`;
}

function compareStrings(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function compareCrates(a, b) {
  return compareStrings(a.name, b.name) || compareStrings(a.version, b.version);
}

function cargoMetadata() {
  let raw;
  try {
    raw = execFileSync(
      'cargo',
      [
        'metadata',
        '--manifest-path',
        MANIFEST,
        '--format-version',
        '1',
        '--filter-platform',
        WINDOWS_TARGET,
        '--locked',
      ],
      { encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 },
    );
  } catch (error) {
    fail(
      `cargo metadata failed (is cargo on PATH?): ${error.stderr?.toString().trim() || error.message}`,
    );
  }
  try {
    return JSON.parse(raw);
  } catch (error) {
    fail(`could not parse cargo metadata output: ${error.message}`);
  }
}

function isProcMacro(pkg) {
  return (pkg.targets ?? []).some((target) => (target.kind ?? []).includes('proc-macro'));
}

/**
 * Normal (non-dev, non-build) dependency closure of the root package.
 *
 * `--filter-platform` has already reduced the resolve graph to the Windows
 * target. Proc-macro packages are build-time-only: their code is not linked
 * into the executable, so they are skipped by default (and not traversed).
 * Pass `includeProcMacros` to get them anyway (used for the MPL source
 * availability list).
 */
function normalDependencyClosure(metadata, { includeProcMacros = false } = {}) {
  const packagesById = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodesById = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const root = metadata.packages.find(
    (pkg) => pkg.name === ROOT_PACKAGE && metadata.workspace_members.includes(pkg.id),
  );
  if (!root) fail(`package "${ROOT_PACKAGE}" not found in the cargo workspace`);

  const found = new Map();
  const visited = new Set([root.id]);
  const queue = [root.id];
  while (queue.length > 0) {
    const node = nodesById.get(queue.shift());
    if (!node) continue;
    for (const dep of node.deps ?? []) {
      const isNormal = (dep.dep_kinds ?? []).some(
        (kind) => kind.kind == null || kind.kind === 'normal',
      );
      if (!isNormal) continue;
      const pkg = packagesById.get(dep.pkg);
      if (!pkg || visited.has(pkg.id)) continue;
      if (!includeProcMacros && isProcMacro(pkg)) continue;
      visited.add(pkg.id);
      queue.push(pkg.id);
      if (pkg.id !== root.id) found.set(pkg.id, pkg);
    }
  }
  return [...found.values()];
}

// LICENSE, LICENCE, LICENSE-MIT, LICENSE.md, COPYING, NOTICE, ... (any case).
const LICENSE_FILE_RE = /^(?:licen[cs]e|copying|notice)/i;

function relativeForDisplay(file) {
  return path.relative(REPO_ROOT, file).split(path.sep).join('/');
}

function readLicenseFile(file, name) {
  let stat;
  try {
    stat = fs.statSync(file);
  } catch (error) {
    fail(`cannot read license file ${relativeForDisplay(file)}: ${error.message}`);
  }
  if (!stat.isFile()) fail(`license file ${relativeForDisplay(file)} is not a regular file`);
  return {
    name,
    text: normalizeText(fs.readFileSync(file, 'utf8')),
    path: path.resolve(file),
  };
}

function compareLicenseFiles(a, b) {
  return compareStrings(a.name.toLowerCase(), b.name.toLowerCase());
}

function readLicenseFiles(dir) {
  let names;
  try {
    names = fs.readdirSync(dir);
  } catch (error) {
    fail(`cannot read crate directory ${dir}: ${error.message}`);
  }
  const files = [];
  for (const name of names) {
    if (!LICENSE_FILE_RE.test(name)) continue;
    const file = path.join(dir, name);
    let stat;
    try {
      stat = fs.statSync(file);
    } catch {
      continue;
    }
    if (stat.isFile()) {
      files.push({
        name,
        text: normalizeText(fs.readFileSync(file, 'utf8')),
        path: path.resolve(file),
      });
    }
  }
  return files.sort(compareLicenseFiles);
}

/**
 * The checked-in license override for a crate, if any.
 *
 * tools/third-party-licenses/<crate>-<version>/ holds the upstream license
 * file(s) plus a SOURCE file whose non-empty lines name the exact
 * tag/commit-pinned URL(s) the texts came from (and may explain how they were
 * obtained). Returns null when there is no override directory.
 */
function readOverride(crate) {
  const dir = path.join(OVERRIDES_DIR, `${crate.name}-${crate.version}`);
  let names;
  try {
    names = fs.readdirSync(dir);
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    fail(`cannot read license override ${relativeForDisplay(dir)}: ${error.message}`);
  }

  const files = names
    .filter((name) => name !== 'SOURCE' && LICENSE_FILE_RE.test(name))
    .map((name) => readLicenseFile(path.join(dir, name), name))
    .sort(compareLicenseFiles);
  if (files.length === 0) {
    fail(
      `license override ${relativeForDisplay(dir)} contains no license file ` +
        '(expected a LICENSE, COPYING or NOTICE file)',
    );
  }

  let source;
  try {
    source = normalizeText(fs.readFileSync(path.join(dir, 'SOURCE'), 'utf8'))
      .split('\n')
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
  } catch (error) {
    fail(
      `license override ${relativeForDisplay(dir)} has no readable SOURCE file ` +
        `naming the upstream URL(s): ${error.message}`,
    );
  }
  if (source.length === 0) {
    fail(`license override ${relativeForDisplay(dir)}/SOURCE is empty`);
  }

  return { files, source };
}

function crateRecords(metadata) {
  return normalDependencyClosure(metadata)
    .map((pkg) => {
      const dir = path.dirname(pkg.manifest_path);
      const files = readLicenseFiles(dir);
      const licenseFile = pkg.license_file ?? null;

      // A manifest may point at a license file whose name the LICENSE_FILE_RE
      // scan would not pick up. Read it too, unless it is already present.
      if (licenseFile) {
        const resolved = path.isAbsolute(licenseFile)
          ? licenseFile
          : path.join(dir, licenseFile);
        const seen = new Set(files.map((file) => file.path));
        if (!seen.has(path.resolve(resolved))) {
          const display = path.relative(dir, resolved).split(path.sep).join('/');
          files.push(readLicenseFile(resolved, display));
          files.sort(compareLicenseFiles);
        }
      }

      const crate = {
        name: pkg.name,
        version: pkg.version,
        license: pkg.license ?? null,
        licenseFile,
        repository: pkg.repository ?? null,
        files,
        override: null,
      };
      if (files.length === 0) {
        crate.override = readOverride(crate);
        if (crate.override) crate.files = crate.override.files;
      }
      return crate;
    })
    .sort(compareCrates);
}

/**
 * No crate may reach the notices with only an SPDX expression: it needs real
 * copyright/permission text, either shipped by its package or checked in
 * under tools/third-party-licenses/.
 */
function assertEveryCrateHasLicenseText(crates) {
  const missing = crates.filter((crate) => crate.files.length === 0);
  if (missing.length === 0) return;
  fail(
    `no license text for ${missing.map((crate) => `${crate.name} ${crate.version}`).join(', ')}: ` +
      'the package ships no LICENSE/COPYING/NOTICE file and there is no override under ' +
      'tools/third-party-licenses/<crate>-<version>/. Add the upstream license file(s) ' +
      'and a SOURCE file naming the exact tag/commit-pinned URL(s).',
  );
}

function licenseExpression(crate) {
  if (crate.license) return crate.license;
  if (crate.licenseFile) return `license file: ${crate.licenseFile}`;
  return 'no license declared in package metadata';
}

function crateLines(crate, indent = '  ') {
  const lines = [`${indent}${crate.name} ${crate.version} — ${licenseExpression(crate)}`];
  lines.push(`${indent}  repository: ${crate.repository ?? '(none declared)'}`);
  if (crate.override) {
    lines.push(`${indent}  license source:`);
    for (const line of crate.override.source) lines.push(`${indent}    ${line}`);
  }
  return lines;
}

function appendLicenseFiles(lines, files) {
  for (const file of files) {
    lines.push('');
    lines.push(`${SUBRULE}`);
    lines.push(file.name);
    lines.push(`${SUBRULE}`);
    lines.push(...block(file.text).replace(/\n$/, '').split('\n'));
  }
}

function rustCratesSection(metadata) {
  const crates = crateRecords(metadata);
  assertEveryCrateHasLicenseText(crates);

  const groupsByText = new Map();
  for (const crate of crates) {
    const key = crate.files.map((file) => `${file.name}\u0000${file.text}`).join('\u0000\u0000');
    if (!groupsByText.has(key)) groupsByText.set(key, []);
    groupsByText.get(key).push(crate);
  }
  const groups = [...groupsByText.values()].sort((a, b) => compareCrates(a[0], b[0]));
  const overrideCount = crates.filter((crate) => crate.override !== null).length;

  const lines = [];
  lines.push(RULE);
  lines.push('RUST CRATES LINKED INTO THE APPLICATION');
  lines.push(RULE);
  lines.push('');
  lines.push(
    `Hearthside Reader's Windows executable (${WINDOWS_TARGET}) links the Rust`,
  );
  lines.push(
    'crates listed below. Crates that share an identical set of license files are',
  );
  lines.push(
    'grouped so each license text is reproduced once. Where an upstream package',
  );
  lines.push(
    'ships no license file of its own, the text comes from the checked-in',
  );
  lines.push(
    'tools/third-party-licenses/<crate>-<version>/ override, which names the exact',
  );
  lines.push(
    'tag/commit-pinned upstream source. The license expression is the crate\'s own',
  );
  lines.push(
    'declaration in its Cargo.toml metadata.',
  );

  groups.forEach((group, index) => {
    lines.push('');
    lines.push(SUBRULE);
    lines.push(
      `License text shared by ${group.length} crate${group.length === 1 ? '' : 's'} (group ${index + 1})`,
    );
    lines.push(SUBRULE);
    for (const crate of group) {
      lines.push('');
      lines.push(...crateLines(crate));
    }
    appendLicenseFiles(lines, group[0].files);
  });

  return { lines, crateCount: crates.length, groupCount: groups.length, overrideCount };
}

function mplSection(metadata) {
  const mplCrates = normalDependencyClosure(metadata, { includeProcMacros: true })
    .filter((pkg) => /MPL-2\.0/i.test(pkg.license ?? ''))
    .sort(compareCrates);

  const lines = [];
  lines.push('');
  lines.push(RULE);
  lines.push('MPL-2.0 SOURCE CODE AVAILABILITY');
  lines.push(RULE);
  lines.push('');
  lines.push('The crates below are licensed under the Mozilla Public License 2.0.');
  lines.push('They are used unmodified. The source code of each exact version is');
  lines.push('available from crates.io:');
  lines.push('');
  for (const pkg of mplCrates) {
    lines.push(`  ${pkg.name} ${pkg.version} — https://crates.io/crates/${pkg.name}/${pkg.version}`);
  }
  if (mplCrates.some(isProcMacro)) {
    lines.push('');
    lines.push(
      'Crates marked below are build-time procedural macros, not linked into the',
    );
    lines.push('executable.');
    for (const pkg of mplCrates.filter(isProcMacro)) {
      lines.push(`  ${pkg.name} ${pkg.version} (build-time procedural macro)`);
    }
  }
  return lines;
}

function pdfiumSection() {
  let entries;
  try {
    entries = fs
      .readdirSync(PDFIUM_LICENSES_DIR, { withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => entry.name)
      .sort(compareStrings);
  } catch (error) {
    fail(
      `cannot read ${path.relative(REPO_ROOT, PDFIUM_LICENSES_DIR)} (${error.code ?? error.message}); ` +
        'run tools/fetch-pdfium.sh to install PDFium and its license files',
    );
  }
  if (entries.length === 0) {
    fail(
      `${path.relative(REPO_ROOT, PDFIUM_LICENSES_DIR)} is empty; run tools/fetch-pdfium.sh`,
    );
  }
  if (!entries.includes('pdfium.txt')) {
    fail(
      `${path.relative(REPO_ROOT, PDFIUM_LICENSES_DIR)}/pdfium.txt is missing; run tools/fetch-pdfium.sh`,
    );
  }
  // PDFium's own license first, then the libraries compiled into the DLL.
  entries = ['pdfium.txt', ...entries.filter((name) => name !== 'pdfium.txt')].filter((name) =>
    entries.includes(name),
  );
  const wrapperLicense = path.join(PDFIUM_DIR, 'LICENSE.pdfium-binaries');
  const version = (() => {
    try {
      return normalizeText(fs.readFileSync(path.join(PDFIUM_DIR, 'VERSION.txt'), 'utf8')).trim();
    } catch {
      return null;
    }
  })();

  const lines = [];
  lines.push('');
  lines.push(RULE);
  lines.push('PDFIUM AND THE LIBRARIES COMPILED INTO pdfium.dll');
  lines.push(RULE);
  lines.push('');
  lines.push('Hearthside Reader renders PDF pages with PDFium (BSD-3-Clause),');
  lines.push(
    'distributed as the prebuilt pdfium-binaries build of the Chromium PDFium',
  );
  lines.push(
    'project (https://github.com/bblanchon/pdfium-binaries). The DLL embeds',
  );
  lines.push('third-party libraries whose licenses are reproduced in this section.');
  if (version) {
    lines.push(`The shipped build reports: ${version.split('\n').join(', ')}.`);
  }
  lines.push('');

  for (const name of entries) {
    const component = PDFIUM_COMPONENTS[name] ?? name;
    lines.push(SUBRULE);
    lines.push(`licenses/${name} — ${component}`);
    lines.push(SUBRULE);
    lines.push(...block(fs.readFileSync(path.join(PDFIUM_LICENSES_DIR, name), 'utf8')).replace(/\n$/, '').split('\n'));
    lines.push('');
  }

  if (!fs.existsSync(wrapperLicense)) {
    fail(
      'src-tauri/pdfium/LICENSE.pdfium-binaries is missing; run tools/fetch-pdfium.sh',
    );
  }
  lines.push(SUBRULE);
  lines.push('LICENSE.pdfium-binaries — bblanchon/pdfium-binaries packaging');
  lines.push(SUBRULE);
  lines.push(...block(fs.readFileSync(wrapperLicense, 'utf8')).replace(/\n$/, '').split('\n'));
  return lines;
}

function stPageFlipSection() {
  if (!fs.existsSync(STPAGEFLIP_LICENSE)) {
    fail('src/vendor/LICENSE.StPageFlip is missing');
  }
  const license = normalizeText(fs.readFileSync(STPAGEFLIP_LICENSE, 'utf8'))
    .replace(/\n+$/, '')
    .split('\n');
  return [
    '',
    RULE,
    'STPAGEFLIP (VENDORED, MODIFIED FORK)',
    RULE,
    '',
    'Hearthside Reader ships a modified fork of StPageFlip, a page-flip',
    'animation library by Nodlik (https://github.com/Nodlik/StPageFlip),',
    'under the MIT License reproduced below. The fork lives in',
    'src/vendor/page-flip.js and src/vendor/page-flip.css, with a copy for',
    'the design mockup in mockup/vendor/page-flip.js.',
    '',
    'Modifications for Hearthside Reader (see docs/PROJECT_STATE.md):',
    '  - added a deterministic `singlePage` setting for one-page hosts;',
    '  - HTMLRender.clear() hides only the pages that were visible in the',
    '    previous frame (O(1)) instead of walking every page each frame;',
    '  - in the application copy, the library\'s self-injected stylesheet was',
    '    extracted to src/vendor/page-flip.css (the app CSP forbids runtime',
    '    <style> injection); the mockup copy keeps the injection.',
    '',
    ...license,
  ];
}

function fontSection() {
  if (!fs.existsSync(FONT_OFL)) fail('src/assets/fonts/OFL.txt is missing');
  const license = normalizeText(fs.readFileSync(FONT_OFL, 'utf8'))
    .replace(/\n+$/, '')
    .split('\n');
  return [
    '',
    RULE,
    'PRESS START 2P FONT',
    RULE,
    '',
    'Hearthside Reader embeds the "Press Start 2P" font (by CodeMan38) under',
    'the SIL Open Font License 1.1, reproduced below. The font is a Reserved',
    'Font Name; see the license for the conditions that apply to it.',
    '',
    ...license,
  ];
}

function sqliteSection() {
  return [
    '',
    RULE,
    'SQLITE',
    RULE,
    '',
    'Hearthside Reader stores its local library in SQLite, compiled into the',
    'application through rusqlite\'s bundled build. SQLite is in the public',
    'domain (https://www.sqlite.org/copyright.html): no license text or',
    'attribution is required. This line is a courtesy notice only.',
  ];
}

function build() {
  const metadata = cargoMetadata();
  const rust = rustCratesSection(metadata);

  const lines = [
    'Hearthside Reader — Third-Party Notices',
    RULE,
    '',
    'Hearthside Reader is distributed with the third-party components listed in',
    'this file. The license texts below are reproduced verbatim from the',
    'components themselves.',
    '',
    'This file is generated from the dependency metadata by',
    'tools/gen-third-party-notices.mjs. Do not edit it by hand: change the',
    'generator or the dependencies, then run',
    '',
    '    node tools/gen-third-party-notices.mjs',
    '',
    'and commit the regenerated src-tauri/THIRD_PARTY_NOTICES.txt.',
    '',
    ...rust.lines,
    ...mplSection(metadata),
    ...pdfiumSection(),
    ...stPageFlipSection(),
    ...fontSection(),
    ...sqliteSection(),
    '',
    RULE,
    'END OF THIRD-PARTY NOTICES',
    RULE,
    '',
  ];
  return {
    text: lines.join('\n'),
    crateCount: rust.crateCount,
    groupCount: rust.groupCount,
    overrideCount: rust.overrideCount,
  };
}

function main() {
  const args = process.argv.slice(2);
  const check = args.includes('--check');
  const unknown = args.filter((arg) => arg !== '--check');
  if (unknown.length > 0) {
    fail(`unknown option(s): ${unknown.join(' ')}\nusage: node tools/gen-third-party-notices.mjs [--check]`);
  }

  const { text, crateCount, groupCount, overrideCount } = build();

  if (check) {
    const relative = path.relative(REPO_ROOT, OUTPUT);
    let committed;
    try {
      committed = fs.readFileSync(OUTPUT, 'utf8');
    } catch {
      fail(`${relative} is missing; run: node tools/gen-third-party-notices.mjs`);
    }
    const actual = normalizeText(committed);
    const expected = normalizeText(text);
    if (actual === expected) {
      console.log(
        `ok: ${relative} is up to date (${crateCount} crates, ` +
          `${groupCount} license groups, ${overrideCount} overrides)`,
      );
      return;
    }
    const actualLines = actual.split('\n');
    const expectedLines = expected.split('\n');
    let line = 0;
    while (
      line < actualLines.length &&
      line < expectedLines.length &&
      actualLines[line] === expectedLines[line]
    ) {
      line += 1;
    }
    const show = (value) => (value === undefined ? '<end of file>' : JSON.stringify(value));
    fail(
      `${relative} is out of date; run: node tools/gen-third-party-notices.mjs\n` +
        `  first difference at line ${line + 1}:\n` +
        `    committed: ${show(actualLines[line])}\n` +
        `    generated: ${show(expectedLines[line])}`,
    );
  }

  fs.writeFileSync(OUTPUT, text, 'utf8');
  console.log(
    `wrote ${path.relative(REPO_ROOT, OUTPUT)}: ${crateCount} crates, ` +
      `${groupCount} license groups, ${overrideCount} license overrides`,
  );
}

main();
