import {
  MdArrowBack,
  MdArrowDropDown,
  MdArrowDropUp,
  MdArrowForward,
  MdArrowUpward,
  MdCreateNewFolder,
  MdDelete,
  MdDownload,
  MdEdit,
  MdHome,
  MdRefresh,
} from "react-icons/md";
import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { getFileIcon } from "@/components/icons";
import { getErrorMessage } from "@/lib/errors";
import { invoke } from "@/lib/invoke";
import { cn, formatSize } from "@/lib/utils";
import type { FileEntry } from "@/types/global";

interface ContainerFileExplorerProps {
  sessionId: string;
  containerId: string;
  containerName: string;
  onBack: () => void;
}

type SortColumn = "name" | "size" | "permissions" | "owner";
type SortDirection = "asc" | "desc";

const COLUMNS: { id: SortColumn; labelKey: string; width: number; align?: "right" }[] = [
  { id: "name", labelKey: "fileExplorer.name", width: 260 },
  { id: "size", labelKey: "fileExplorer.size", width: 80, align: "right" },
  { id: "permissions", labelKey: "fileExplorer.permissions", width: 110 },
  { id: "owner", labelKey: "fileExplorer.owner", width: 90 },
];

const GRID_TEMPLATE = `${COLUMNS.map((c) => `${c.width}px`).join(" ")} 1fr`;

function joinPath(parent: string, name: string): string {
  if (parent === "/") return `/${name}`;
  return `${parent}/${name}`;
}

function parentOf(path: string): string {
  if (path === "/" || !path) return "/";
  const parts = path.split("/").filter(Boolean);
  if (parts.length <= 1) return "/";
  return "/" + parts.slice(0, -1).join("/");
}

function naturalCompare(a: string, b: string) {
  return a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" });
}

const PARENT_ENTRY: FileEntry = {
  name: "..",
  is_dir: true,
  is_symlink: false,
  size: 0,
  permissions: "",
  owner: "",
  group: "",
  mtime: 0,
};

export default function ContainerFileExplorer({
  sessionId,
  containerId,
  containerName,
  onBack,
}: ContainerFileExplorerProps) {
  const { t } = useTranslation();
  const [path, setPath] = useState("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedName, setSelectedName] = useState<string | null>(null);
  const [sortCol, setSortCol] = useState<SortColumn>("name");
  const [sortDir, setSortDir] = useState<SortDirection>("asc");
  const [history, setHistory] = useState<string[]>([]);
  const [historyIdx, setHistoryIdx] = useState(-1);
  const [filePreview, setFilePreview] = useState<{
    name: string;
    content: string;
    loading: boolean;
  } | null>(null);

  const loadDir = useCallback(
    async (dirPath: string, pushHistory: boolean) => {
      if (!sessionId || !containerId) return;
      setLoading(true);
      setError(null);
      setSelectedName(null);
      setFilePreview(null);
      try {
        const result = await invoke<FileEntry[]>("list_container_dir", {
          sessionId,
          containerId,
          path: dirPath,
        });
        const withParent: FileEntry[] = dirPath !== "/" ? [PARENT_ENTRY, ...result] : result;
        setEntries(withParent);
        setPath(dirPath);
        if (pushHistory) {
          setHistory((h) => [...h.slice(0, historyIdx + 1), dirPath]);
          setHistoryIdx((i) => i + 1);
        }
      } catch (err) {
        setError(getErrorMessage(err));
        setEntries([]);
      } finally {
        setLoading(false);
      }
    },
    [sessionId, containerId, historyIdx],
  );

  // Initial load — start at root "/"
  useEffect(() => {
    setHistory([]);
    setHistoryIdx(-1);
    void loadDir("/", true);
  }, [sessionId, containerId]); // eslint-disable-line react-hooks/exhaustive-deps

  const sorted = useMemo(() => {
    const list = [...entries];
    list.sort((a, b) => {
      if (a.name === "..") return -1;
      if (b.name === "..") return 1;
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      let cmp = 0;
      switch (sortCol) {
        case "size":
          cmp = a.size - b.size;
          break;
        case "permissions":
          cmp = naturalCompare(a.permissions, b.permissions);
          break;
        case "owner":
          cmp = naturalCompare(a.owner, b.owner);
          break;
        default:
          cmp = naturalCompare(a.name, b.name);
          break;
      }
      if (cmp !== 0) return sortDir === "asc" ? cmp : -cmp;
      return naturalCompare(a.name, b.name);
    });
    return list;
  }, [entries, sortCol, sortDir]);

  const handleSort = (col: SortColumn) => {
    if (col === sortCol) {
      setSortDir((d) => (d === "asc" ? "desc" : "asc"));
    } else {
      setSortCol(col);
      setSortDir("asc");
    }
  };

  const canGoBack = historyIdx > 0;
  const canGoForward = historyIdx < history.length - 1;

  const goBack = () => {
    if (!canGoBack) return;
    const newIdx = historyIdx - 1;
    setHistoryIdx(newIdx);
    void loadDir(history[newIdx], false);
  };

  const goForward = () => {
    if (!canGoForward) return;
    const newIdx = historyIdx + 1;
    setHistoryIdx(newIdx);
    void loadDir(history[newIdx], false);
  };

  const goUp = () => {
    const parent = parentOf(path);
    if (parent !== path) void loadDir(parent, true);
  };

  const goHome = () => {
    void loadDir("/", true);
  };

  const refresh = () => {
    void loadDir(path, false);
  };

  const handleClick = (entry: FileEntry) => {
    if (entry.name === "..") {
      goUp();
      return;
    }
    if (entry.is_dir) {
      void loadDir(joinPath(path, entry.name), true);
    } else {
      // Open file preview
      const filePath = joinPath(path, entry.name);
      setFilePreview({ name: entry.name, content: "", loading: true });
      invoke<string>("read_container_file_text", { sessionId, containerId, path: filePath })
        .then((content) => {
          setFilePreview({ name: entry.name, content: content ?? "", loading: false });
        })
        .catch((err) => {
          setFilePreview({
            name: entry.name,
            content: getErrorMessage(err),
            loading: false,
          });
        });
    }
  };

  const handleDownload = async (entry: FileEntry) => {
    try {
      const filePath = joinPath(path, entry.name);
      const result = await invoke<{ path: string }>("download_container_file", {
        sessionId,
        containerId,
        remotePath: filePath,
      });
      toast.success(t("fileExplorer.downloadSuccess", { name: result.path }));
    } catch (err) {
      toast.error(getErrorMessage(err));
    }
  };

  const handleRename = async (entry: FileEntry) => {
    const newName = window.prompt(t("common.rename"), entry.name);
    if (!newName || newName === entry.name) return;
    try {
      const oldPath = joinPath(path, entry.name);
      const newPath = joinPath(path, newName);
      await invoke("rename_container_file", {
        sessionId,
        containerId,
        oldPath,
        newPath,
      });
      toast.success(t("common.renameSuccess"));
      refresh();
    } catch (err) {
      toast.error(getErrorMessage(err));
    }
  };

  const handleDelete = async (entry: FileEntry) => {
    if (!window.confirm(t("fileExplorer.sureDelete", { name: entry.name }))) return;
    try {
      const filePath = joinPath(path, entry.name);
      await invoke("delete_container_file", {
        sessionId,
        containerId,
        path: filePath,
        isDir: entry.is_dir,
      });
      toast.success(t("common.deleteSuccess"));
      refresh();
    } catch (err) {
      toast.error(getErrorMessage(err));
    }
  };

  const handleCreateDir = async () => {
    const name = window.prompt(t("fileExplorer.newFolderName"));
    if (!name) return;
    try {
      const dirPath = joinPath(path, name);
      await invoke("create_container_dir", {
        sessionId,
        containerId,
        path: dirPath,
      });
      toast.success(t("fileExplorer.folderCreated"));
      refresh();
    } catch (err) {
      toast.error(getErrorMessage(err));
    }
  };

  const handleCreateFile = async () => {
    const name = window.prompt(t("fileExplorer.newFileName"));
    if (!name) return;
    try {
      const filePath = joinPath(path, name);
      await invoke("create_container_file", {
        sessionId,
        containerId,
        path: filePath,
      });
      toast.success(t("fileExplorer.fileCreated"));
      refresh();
    } catch (err) {
      toast.error(getErrorMessage(err));
    }
  };

  // Breadcrumb segments
  const breadcrumbs = useMemo(() => {
    if (path === "/" || !path) return [{ name: "/", path: "/" }];
    const parts = path.split("/").filter(Boolean);
    const crumbs = [{ name: "/", path: "/" }];
    let current = "";
    for (const part of parts) {
      current = current === "" ? `/${part}` : `${current}/${part}`;
      crumbs.push({ name: part, path: current });
    }
    return crumbs;
  }, [path]);

  return (
    <div className="flex h-full flex-col overflow-hidden">
      {/* Panel header with container name + back button */}
      <div className="flex shrink-0 items-center gap-1 border-b px-2 py-1.5">
        <Button variant="ghost" size="sm" className="h-7 gap-1 px-2" onClick={onBack}>
          <MdArrowBack className="h-4 w-4" />
          <span className="text-xs">{t("common.back")}</span>
        </Button>
        <div className="flex min-w-0 items-center gap-1">
          <span className="truncate text-xs font-medium text-muted-foreground">
            {containerName}
          </span>
        </div>
      </div>

      {/* Toolbar */}
      <div className="flex shrink-0 items-center gap-0.5 border-b px-1 py-1">
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          disabled={!canGoBack}
          onClick={goBack}
          title={t("fileExplorer.back")}
        >
          <MdArrowBack className="h-4 w-4" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          disabled={!canGoForward}
          onClick={goForward}
          title={t("fileExplorer.forward")}
        >
          <MdArrowForward className="h-4 w-4" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          onClick={goUp}
          title={t("fileExplorer.goUp")}
        >
          <MdArrowUpward className="h-4 w-4" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          onClick={goHome}
          title={t("fileExplorer.home")}
        >
          <MdHome className="h-4 w-4" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          onClick={refresh}
          title={t("common.refresh")}
        >
          <MdRefresh className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
        </Button>
        <div className="mx-1 h-4 w-px bg-border" />
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          onClick={handleCreateDir}
          title={t("fileExplorer.newFolder")}
        >
          <MdCreateNewFolder className="h-4 w-4" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 w-7 p-0"
          onClick={handleCreateFile}
          title={t("fileExplorer.newFile")}
        >
          <MdEdit className="h-4 w-4" />
        </Button>
      </div>

      {/* Breadcrumbs */}
      <div className="flex shrink-0 items-center gap-0.5 overflow-x-auto border-b px-2 py-1">
        {breadcrumbs.map((crumb, idx) => (
          <div key={crumb.path} className="flex items-center gap-0.5">
            {idx > 0 && <span className="text-xs text-muted-foreground">/</span>}
            <button
              type="button"
              className="rounded px-1 py-0.5 text-xs hover:bg-accent"
              onClick={() => void loadDir(crumb.path, true)}
            >
              {crumb.name}
            </button>
          </div>
        ))}
      </div>

      {/* Main content: file list + optional preview */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <div className="flex min-w-0 flex-1 flex-col overflow-hidden">
          {/* Column headers */}
          <div
            className="flex shrink-0 border-b"
            style={{ background: "var(--df-header-bg, var(--muted))" }}
          >
            {COLUMNS.map((col) => {
              const active = col.id === sortCol;
              const Icon = active ? (sortDir === "asc" ? MdArrowDropUp : MdArrowDropDown) : null;
              return (
                <button
                  key={col.id}
                  type="button"
                  className={cn(
                    "flex h-7 items-center gap-0.5 border-r px-2 text-[0.625rem] font-medium transition-colors hover:text-foreground",
                    col.align === "right" && "justify-end",
                    active ? "text-primary" : "text-muted-foreground",
                  )}
                  style={{ borderColor: "var(--df-border)" }}
                  onClick={() => handleSort(col.id)}
                >
                  <span className="truncate">{t(col.labelKey)}</span>
                  {active && Icon ? <Icon className="h-3.5 w-3.5" /> : null}
                </button>
              );
            })}
            <div className="flex-1 border-r" style={{ borderColor: "var(--df-border)" }} />
          </div>

          {/* File list */}
          <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
            {loading && entries.length === 0 ? (
              <div className="flex items-center justify-center py-8 text-xs text-muted-foreground">
                {t("common.loading")}
              </div>
            ) : error ? (
              <div className="p-4 text-sm text-destructive">{error}</div>
            ) : sorted.length === 0 ? (
              <div className="p-4 text-center text-xs text-muted-foreground">
                {t("common.empty")}
              </div>
            ) : (
              sorted.map((entry) => {
                const isParent = entry.name === "..";
                const icon = isParent ? null : getFileIcon(entry);
                const isSelected = selectedName === entry.name;
                return (
                  <ContextMenu key={entry.name}>
                    <ContextMenuTrigger asChild>
                      <div
                        className={cn(
                          "grid cursor-pointer items-center border-b transition-colors",
                          isSelected ? "bg-primary/10" : "hover:bg-sky-500/[0.06]",
                        )}
                        style={{
                          gridTemplateColumns: GRID_TEMPLATE,
                          borderColor: "var(--df-border)",
                        }}
                        onClick={() => {
                          setSelectedName(entry.name);
                          handleClick(entry);
                        }}
                      >
                        {/* Name */}
                        <div
                          className="flex min-w-0 items-center gap-1.5 border-r px-2 py-1"
                          style={{ borderColor: "var(--df-border)" }}
                        >
                          {isParent ? (
                            <span className="text-xs text-muted-foreground">📁 ..</span>
                          ) : (
                            <>
                              {icon && (
                                <icon.icon className={cn("h-4 w-4 shrink-0", icon.color)} />
                              )}
                              <span className="truncate font-mono text-xs">{entry.name}</span>
                            </>
                          )}
                        </div>
                        {/* Size */}
                        <div
                          className="border-r px-2 py-1 text-right text-[0.625rem] text-muted-foreground"
                          style={{ borderColor: "var(--df-border)" }}
                        >
                          {entry.is_dir ? "-" : formatSize(entry.size)}
                        </div>
                        {/* Permissions */}
                        <div
                          className="border-r px-2 py-1 font-mono text-[0.625rem] text-muted-foreground"
                          style={{ borderColor: "var(--df-border)" }}
                        >
                          {entry.permissions || "-"}
                        </div>
                        {/* Owner */}
                        <div className="px-2 py-1 truncate text-[0.625rem] text-muted-foreground">
                          {entry.owner || "-"}
                        </div>
                        {/* Spacer */}
                        <div />
                      </div>
                    </ContextMenuTrigger>
                    {!isParent && (
                      <ContextMenuContent>
                        {!entry.is_dir && (
                          <>
                            <ContextMenuItem onSelect={() => handleClick(entry)}>
                              <MdEdit className="mr-2 h-4 w-4" /> {t("common.open")}
                            </ContextMenuItem>
                            <ContextMenuItem onSelect={() => void handleDownload(entry)}>
                              <MdDownload className="mr-2 h-4 w-4" />{" "}
                              {t("fileExplorer.download")}
                            </ContextMenuItem>
                            <ContextMenuSeparator />
                          </>
                        )}
                        <ContextMenuItem onSelect={() => void handleRename(entry)}>
                          <MdEdit className="mr-2 h-4 w-4" /> {t("common.rename")}
                        </ContextMenuItem>
                        <ContextMenuSeparator />
                        <ContextMenuItem
                          className="text-destructive"
                          onSelect={() => void handleDelete(entry)}
                        >
                          <MdDelete className="mr-2 h-4 w-4" /> {t("common.delete")}
                        </ContextMenuItem>
                      </ContextMenuContent>
                    )}
                  </ContextMenu>
                );
              })
            )}
          </div>
        </div>

        {/* File preview panel */}
        {filePreview && (
          <div className="flex w-[280px] shrink-0 flex-col border-l">
            <div className="shrink-0 border-b px-3 py-2">
              <div className="truncate font-mono text-xs font-semibold">{filePreview.name}</div>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden p-3">
              {filePreview.loading ? (
                <div className="flex items-center justify-center py-8 text-xs text-muted-foreground">
                  {t("common.loading")}
                </div>
              ) : (
                <pre className="whitespace-pre-wrap break-all font-mono text-xs leading-relaxed">
                  {filePreview.content}
                </pre>
              )}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
