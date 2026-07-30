import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const releaseRoot = path.join(root, "release-server");
const manifestPath = path.join(releaseRoot, "latest.json");
const updateBaseUrl = "https://fangqiao-updates.vercel.app";

const readArguments = (values) => {
  const result = new Map();
  for (let index = 0; index < values.length; index += 1) {
    const value = values[index];
    if (!value.startsWith("--")) continue;
    const next = values[index + 1];
    if (!next || next.startsWith("--")) {
      throw new Error(`参数 ${value} 缺少值。`);
    }
    result.set(value.slice(2), next);
    index += 1;
  }
  return result;
};

const args = readArguments(process.argv.slice(2));
const target = args.get("target");
const artifactValue = args.get("artifact");
const notes =
  args.get("notes") ||
  "方桥已更新。建议所有参与联机的玩家升级到相同版本。";

if (!target || !artifactValue) {
  throw new Error(
    "用法：npm run update:prepare -- --target darwin-aarch64 --artifact <更新包路径> [--notes <更新说明>]",
  );
}

const artifactPath = path.resolve(root, artifactValue);
const signaturePath = path.resolve(
  root,
  args.get("signature") || `${artifactValue}.sig`,
);

if (!existsSync(artifactPath)) {
  throw new Error(`找不到更新包：${artifactPath}`);
}
if (!existsSync(signaturePath)) {
  throw new Error(
    `找不到更新签名：${signaturePath}。请先运行 npm run update:macos-package，或用 Tauri signer 为产物签名。`,
  );
}

const packageMetadata = JSON.parse(
  readFileSync(path.join(root, "package.json"), "utf8"),
);
const version = packageMetadata.version;
const releaseDirectory = path.join(releaseRoot, "releases", `v${version}`);
mkdirSync(releaseDirectory, { recursive: true });

const artifactName = `${target}-${path.basename(artifactPath)}`;
const publishedArtifactPath = path.join(releaseDirectory, artifactName);
copyFileSync(artifactPath, publishedArtifactPath);

let manifest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: {},
};

if (existsSync(manifestPath)) {
  const previous = JSON.parse(readFileSync(manifestPath, "utf8"));
  if (previous.version === version) {
    manifest = {
      ...previous,
      notes,
      pub_date: new Date().toISOString(),
      platforms: { ...previous.platforms },
    };
  }
}

manifest.platforms[target] = {
  signature: readFileSync(signaturePath, "utf8").trim(),
  url: `${updateBaseUrl}/releases/v${version}/${encodeURIComponent(artifactName)}`,
};

writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);

console.log(`已准备方桥 v${version} 更新：`);
console.log(`- 平台：${target}`);
console.log(`- 更新包：${publishedArtifactPath}`);
console.log(`- 清单：${manifestPath}`);
console.log("下一步：npm run update:deploy");
