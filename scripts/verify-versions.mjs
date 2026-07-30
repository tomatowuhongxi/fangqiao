import { readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const packageMetadata = JSON.parse(
  readFileSync(path.join(root, "package.json"), "utf8"),
);
const tauriMetadata = JSON.parse(
  readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8"),
);
const cargoManifest = readFileSync(
  path.join(root, "src-tauri", "Cargo.toml"),
  "utf8",
);
const cargoVersion = cargoManifest.match(
  /^\[package\][\s\S]*?^version\s*=\s*"([^"]+)"/m,
)?.[1];

const versions = {
  "package.json": packageMetadata.version,
  "src-tauri/tauri.conf.json": tauriMetadata.version,
  "src-tauri/Cargo.toml": cargoVersion,
};
const uniqueVersions = new Set(Object.values(versions));

if (uniqueVersions.size !== 1 || uniqueVersions.has(undefined)) {
  const details = Object.entries(versions)
    .map(([file, version]) => `${file}: ${version ?? "未找到"}`)
    .join("\n");
  throw new Error(`方桥版本号不一致：\n${details}`);
}

const version = packageMetadata.version;
const tag = process.env.GITHUB_REF_TYPE === "tag"
  ? process.env.GITHUB_REF_NAME
  : process.argv.find((value) => value.startsWith("v"));

if (tag && tag !== `v${version}`) {
  throw new Error(
    `发布标签 ${tag} 与项目版本 v${version} 不一致。请先同步三个版本号。`,
  );
}

console.log(`方桥版本检查通过：v${version}`);
