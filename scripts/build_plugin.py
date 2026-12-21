from __future__ import annotations

import argparse
import ast
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile

REPO_ROOT = Path(__file__).resolve().parent.parent
FRONTEND_DIR = REPO_ROOT / "frontend"
BACKEND_DIR = REPO_ROOT / "backend"
ASSETS_DIR = REPO_ROOT / "_assets"
DIST_DIR = REPO_ROOT / "dist"
SEMVER_PATTERN = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:[-+][0-9A-Za-z.-]+)?$")

HOST_ROOT_MODULES = {
    "agents",
    "bamboo_engine",
    "chat",
    "client_agents",
    "components",
    "config",
    "mcp_server",
    "pipeline",
    "plugin_system",
    "projects",
    "tasks",
    "time_utils",
    "users",
    "workflows",
}

ALLOWED_HOST_IMPORTS = (
    "plugin_system.base",
    "plugin_system.crypto",
    "plugin_system.sdk",
    "plugin_system.models",
    "projects.models",
    "projects.env_params",
    "projects.param_specs",
    "users.models",
    "users.authentication",
    "users.display",
    "tasks.models",
    "workflows.models",
    "workflows.visibility",
    "config.permissions",
    "config.pagination",
    "pipeline.component_framework",
    "pipeline.core.data",
    "pipeline.core.flow",
    "time_utils",
)


def is_allowed_host_import(module_name: str) -> bool:
    root = module_name.split(".", 1)[0]
    if root not in HOST_ROOT_MODULES:
        return True
    return any(
        module_name == allowed or module_name.startswith(f"{allowed}.")
        for allowed in ALLOWED_HOST_IMPORTS
    )


def check_backend_imports(backend_dir: Path) -> list[str]:
    violations: list[str] = []
    for python_file in sorted(backend_dir.rglob("*.py")):
        if "migrations" in python_file.parts or "__pycache__" in python_file.parts:
            continue
        if python_file.name == "tests.py" or python_file.name.startswith(("tests_", "test_")):
            continue
        tree = ast.parse(python_file.read_text(encoding="utf-8"), filename=str(python_file))
        relative = python_file.relative_to(backend_dir).as_posix()
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                for alias in node.names:
                    if not is_allowed_host_import(alias.name):
                        violations.append(f"{relative}:{node.lineno}: 禁止导入非白名单宿主模块 '{alias.name}'")
            elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                if not is_allowed_host_import(node.module):
                    violations.append(f"{relative}:{node.lineno}: 禁止导入非白名单宿主模块 '{node.module}'")
    return violations


def compute_sha256(file_path: Path) -> str:
    digest = hashlib.sha256()
    with file_path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def build_frontend() -> None:
    npm_command = shutil.which("npm.cmd") or shutil.which("npm")
    if not npm_command:
        raise RuntimeError("未找到 npm 可执行文件，无法构建插件前端。")
    subprocess.run([npm_command, "run", "build"], cwd=str(FRONTEND_DIR), check=True)


def add_directory_to_tar(archive: tarfile.TarFile, source_directory: Path, archive_prefix: str) -> None:
    for item in sorted(source_directory.rglob("*")):
        if "__pycache__" in item.parts or item.suffix in {".pyc", ".pyo"}:
            continue
        if item.is_dir():
            continue
        relative_path = item.relative_to(source_directory).as_posix()
        archive.add(item, arcname=f"{archive_prefix}/{relative_path}")


def package_plugin(skip_frontend_build: bool = False, download_base_url: str = "") -> Path:
    manifest_path = REPO_ROOT / "plugin.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    plugin_id = manifest["id"]
    version = manifest["version"]
    if not SEMVER_PATTERN.match(version):
        raise ValueError(f"版本号格式不合法：{version}")

    violations = check_backend_imports(BACKEND_DIR)
    if violations:
        raise RuntimeError("后端宿主导入白名单检查未通过：\n" + "\n".join(violations))

    if not skip_frontend_build:
        build_frontend()

    frontend_dist = FRONTEND_DIR / "dist"
    if not (frontend_dist / "index.js").exists():
        raise RuntimeError("前端产物 frontend/dist/index.js 不存在，请先构建前端。")

    DIST_DIR.mkdir(parents=True, exist_ok=True)
    archive_name = f"tasknexus-plugin-tencent-cos-{version}.tnpkg"
    archive_path = DIST_DIR / archive_name

    with tarfile.open(archive_path, "w:gz") as archive:
        archive.add(manifest_path, arcname="plugin.json")
        if ASSETS_DIR.is_dir():
            add_directory_to_tar(archive, ASSETS_DIR, "_assets")
        add_directory_to_tar(archive, BACKEND_DIR, "backend")
        add_directory_to_tar(archive, frontend_dist, "frontend/dist")

    sha256 = compute_sha256(archive_path)
    base_url = download_base_url.rstrip("/")
    download_url = f"{base_url}/{archive_name}" if base_url else archive_name

    registry = {
        "schema_version": 1,
        "plugins": [
            {
                "id": plugin_id,
                "name": manifest["name"],
                "description": manifest.get("description", ""),
                "author": manifest.get("author", ""),
                "homepage": manifest.get("homepage", ""),
                "icon": manifest.get("icon", "_assets/icon.svg"),
                "icon_dark": manifest.get("icon_dark", ""),
                "category": manifest.get("category", "devops"),
                "tags": manifest.get("tags", []),
                "optional_dependencies": manifest.get("optional_dependencies", {}),
                "versions": [
                    {
                        "version": version,
                        "min_platform_version": manifest.get("min_platform_version", "1.0.0"),
                        "sdk_version": manifest.get("sdk_version", "^2.9.0"),
                        "download_url": download_url,
                        "sha256": sha256,
                        "size_bytes": archive_path.stat().st_size,
                    }
                ],
            }
        ],
    }
    registry_path = DIST_DIR / "registry.json"
    registry_path.write_text(
        json.dumps(registry, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    print(f"已打包：{archive_path}")
    print(f"SHA256：{sha256}")
    return archive_path


def main() -> int:
    parser = argparse.ArgumentParser(description="构建 tasknexus-plugin-tencent-cos 插件包")
    parser.add_argument("--skip-frontend-build", action="store_true")
    parser.add_argument("--download-base-url", default="")
    arguments = parser.parse_args()
    package_plugin(
        skip_frontend_build=arguments.skip_frontend_build,
        download_base_url=arguments.download_base_url,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
