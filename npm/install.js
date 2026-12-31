#!/usr/bin/env node

const https = require("https");
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");
const os = require("os");

const VERSION = require("./package.json").version;
const REPO = "i18n-agent/i18n-convert";

const PLATFORM_MAP = {
  darwin: {
    x64: "x86_64-apple-darwin",
    arm64: "aarch64-apple-darwin",
  },
  linux: {
    x64: "x86_64-unknown-linux-gnu",
    arm64: "aarch64-unknown-linux-gnu",
  },
  win32: {
    x64: "x86_64-pc-windows-msvc",
    // Windows runs it there as well.
    arm64: "x86_64-pc-windows-msvc",
  },
};

function getTarget() {
  const platform = os.platform();
  const arch = os.arch();

  const platformTargets = PLATFORM_MAP[platform];
  if (!platformTargets) {
    throw new Error(`Unsupported platform: ${platform}`);
  }

  const target = platformTargets[arch];
  if (!target) {
    throw new Error(`Unsupported architecture: ${arch} on ${platform}`);
  }

  return target;
}

function getDownloadUrl(target) {
  const ext = target.includes("windows") ? "zip" : "tar.gz";
  return `https://github.com/${REPO}/releases/download/v${VERSION}/i18n-convert-${target}.${ext}`;
}

function download(url) {
  return new Promise((resolve, reject) => {
    https
      .get(url, (res) => {
        if (res.statusCode === 302 || res.statusCode === 301) {
          return download(res.headers.location).then(resolve).catch(reject);
        }
        if (res.statusCode !== 200) {
          return reject(
            new Error(`Download failed with status ${res.statusCode}: ${url}`)
          );
        }
        const chunks = [];
        res.on("data", (chunk) => chunks.push(chunk));
        res.on("end", () => resolve(Buffer.concat(chunks)));
        res.on("error", reject);
      })
      .on("error", reject);
  });
}

function extract(archive, dir) {
  if (os.platform() === "win32") {
    execFileSync("powershell", [
      "-NoProfile",
      "-Command",
      `Expand-Archive -LiteralPath '${archive.replace(/'/g, "''")}' -DestinationPath '${dir.replace(/'/g, "''")}' -Force`,
    ]);
  } else {
    execFileSync("tar", ["xzf", archive, "-C", dir]);
  }
}

async function main() {
  const target = getTarget();
  const url = getDownloadUrl(target);
  const isWindows = os.platform() === "win32";
  const binaryName = isWindows ? "i18n-convert.exe" : "i18n-convert";
  const binaryPath = path.join(__dirname, "program", binaryName);

  console.log(`Downloading i18n-convert v${VERSION} for ${target}...`);

  let dir;
  try {
    const buffer = await download(url);

    // Unpacked next to its place and moved there as a whole, so that nobody runs a
    // half written program.
    dir = fs.mkdtempSync(path.join(__dirname, "download-"));
    const archive = path.join(dir, isWindows ? "archive.zip" : "archive.tar.gz");
    fs.writeFileSync(archive, buffer);
    extract(archive, dir);
    const extracted = path.join(dir, binaryName);
    if (!fs.existsSync(extracted)) {
      throw new Error(`${binaryName} is not in ${url}`);
    }
    fs.chmodSync(extracted, 0o755);
    fs.mkdirSync(path.dirname(binaryPath), { recursive: true });
    fs.renameSync(extracted, binaryPath);

    console.log(`Successfully installed i18n-convert v${VERSION}`);
  } catch (error) {
    console.error(`Failed to install i18n-convert: ${error.message}`);
    console.error(
      "You can install manually from: https://github.com/i18n-agent/i18n-convert/releases"
    );
    process.exitCode = 1;
  } finally {
    if (dir) {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  }
}

main();
