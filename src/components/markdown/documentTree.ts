import type { SkillFile } from "../../lib/tauri";

export interface FileTreeDirNode {
  kind: "dir";
  name: string;
  path: string;
  children: FileTreeNode[];
}

export interface FileTreeFileNode {
  kind: "file";
  name: string;
  file: SkillFile;
}

export type FileTreeNode = FileTreeDirNode | FileTreeFileNode;

export function buildFileTree(files: SkillFile[], mainFilename: string): FileTreeNode[] {
  const rootDirs = new Map<string, FileTreeDirNode>();
  const rootFiles: FileTreeFileNode[] = [];
  const allDirs = new Map<string, FileTreeDirNode>();
  const rootNodes: FileTreeNode[] = [];

  const getOrCreateDir = (
    parentList: FileTreeNode[],
    map: Map<string, FileTreeDirNode>,
    name: string,
    path: string
  ): FileTreeDirNode => {
    let dir = map.get(path);
    if (!dir) {
      dir = { kind: "dir", name, path, children: [] };
      map.set(path, dir);
      parentList.push(dir);
    }
    return dir;
  };

  for (const file of files) {
    const parts = file.relative_path.split("/").filter(Boolean);
    if (parts.length <= 1) {
      rootFiles.push({ kind: "file", name: file.relative_path, file });
      continue;
    }
    let currentList = rootNodes;
    let currentPath = "";
    for (let i = 0; i < parts.length - 1; i += 1) {
      const segment = parts[i];
      currentPath = currentPath ? `${currentPath}/${segment}` : segment;
      const dir = getOrCreateDir(currentList, i === 0 ? rootDirs : allDirs, segment, currentPath);
      allDirs.set(currentPath, dir);
      currentList = dir.children;
    }
    currentList.push({ kind: "file", name: parts[parts.length - 1], file });
  }

  const mainLower = mainFilename.toLowerCase();
  const sortNodes = (nodes: FileTreeNode[], isRoot: boolean): FileTreeNode[] => {
    const sorted = [...nodes].sort((a, b) => {
      if (isRoot) {
        const aMain = a.kind === "file" && a.file.relative_path.toLowerCase() === mainLower;
        const bMain = b.kind === "file" && b.file.relative_path.toLowerCase() === mainLower;
        if (aMain !== bMain) return aMain ? -1 : 1;
      }
      if (a.kind !== b.kind) return a.kind === "dir" ? -1 : 1;
      return a.name.localeCompare(b.name);
    });
    return sorted.map((node) =>
      node.kind === "dir" ? { ...node, children: sortNodes(node.children, false) } : node
    );
  };

  return sortNodes([...rootNodes, ...rootFiles], true);
}
