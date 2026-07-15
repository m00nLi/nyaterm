import { ChevronRight, Folder, Loader2, RefreshCw, FileText, Home } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { getErrorMessage } from "@/lib/errors";
import { invoke } from "@/lib/invoke";
import { cn } from "@/lib/utils";

interface FileEntry {
  name: string;
  is_dir: boolean;
  is_symlink: boolean;
  size: number;
  permissions: string;
  owner: string;
  group: string;
  mtime: number;
}

interface ContainerFileBrowserDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  sessionId: string;
  containerId: string;
  containerName: string;
}

export default function ContainerFileBrowserDialog({
  open,
  onOpenChange,
  sessionId,
  containerId,
  containerName,
}: ContainerFileBrowserDialogProps) {
  const { t } = useTranslation();
  const [path, setPath] = useState<string>("");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [fileContent, setFileContent] = useState<string | null>(null);
  const [fileLoading, setFileLoading] = useState(false);

  const loadDir = useCallback(
    async (dirPath: string) => {
      if (!sessionId || !containerId) return;
      setLoading(true);
      setError(null);
      setSelectedFile(null);
      setFileContent(null);
      try {
        const result = await invoke<FileEntry[]>("list_container_dir", {
          sessionId,
          containerId,
          path: dirPath,
        });
        setEntries(result);
        setPath(dirPath);
      } catch (err) {
        setError(getErrorMessage(err));
        setEntries([]);
      } finally {
        setLoading(false);
      }
    },
    [sessionId, containerId],
  );

  // Load home dir on open
  useEffect(() => {
    if (!open || !sessionId || !containerId) return;
    (async () => {
      try {
        const home = await invoke<string>("get_container_home_dir", {
          sessionId,
          containerId,
        });
        await loadDir(home || "/");
      } catch (err) {
        // Fallback to root
        await loadDir("/");
      }
    })();
  }, [open, sessionId, containerId, loadDir]);

  const handleEntryClick = useCallback(
    (entry: FileEntry) => {
      if (entry.is_dir) {
        const newPath =
          path === "/" ? `/${entry.name}` : `${path}/${entry.name}`;
        void loadDir(newPath);
      } else {
        // Read file
        const filePath =
          path === "/" ? `/${entry.name}` : `${path}/${entry.name}`;
        setSelectedFile(filePath);
        setFileContent(null);
        setFileLoading(true);
        invoke<{ content: string; size: number }>("read_container_file_text", {
          sessionId,
          containerId,
          path: filePath,
          maxBytes: 1024 * 1024, // 1MB max for preview
        })
          .then((result) => setFileContent(result.content))
          .catch((err) => setFileContent(`Error: ${getErrorMessage(err)}`))
          .finally(() => setFileLoading(false));
      }
    },
    [path, loadDir, sessionId, containerId],
  );

  const navigateTo = useCallback(
    (index: number) => {
      if (index < 0) {
        void loadDir("/");
        return;
      }
      const parts = path.split("/").filter(Boolean);
      const target = "/" + parts.slice(0, index + 1).join("/");
      void loadDir(target || "/");
    },
    [path, loadDir],
  );

  const pathParts = path.split("/").filter(Boolean);

  const formatSize = (bytes: number) => {
    if (bytes < 1024) return `${bytes}B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)}K`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)}M`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)}G`;
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[85vh] flex-col gap-0 p-0 sm:max-w-[800px]">
        <DialogHeader className="border-b px-4 py-3">
          <DialogTitle className="flex items-center gap-2 text-base">
            <Folder className="h-4 w-4 text-sky-500" />
            {t("dockerManager.containerFiles")}: {containerName}
          </DialogTitle>
          <DialogDescription className="sr-only">
            {t("dockerManager.containerFiles")}
          </DialogDescription>
        </DialogHeader>

        {/* Path breadcrumb */}
        <div className="flex items-center gap-1 border-b px-4 py-2 text-sm">
          <Button
            variant="ghost"
            size="sm"
            className="h-7 px-2"
            onClick={() => navigateTo(-1)}
          >
            <Home className="h-3.5 w-3.5" />
          </Button>
          {pathParts.map((part, i) => (
            <div key={i} className="flex items-center gap-1">
              <ChevronRight className="h-3 w-3 text-muted-foreground" />
              <Button
                variant="ghost"
                size="sm"
                className="h-7 px-2 font-mono text-xs"
                onClick={() => navigateTo(i)}
              >
                {part}
              </Button>
            </div>
          ))}
          <div className="ml-auto">
            <Button
              variant="ghost"
              size="sm"
              className="h-7 w-7 p-0"
              onClick={() => loadDir(path)}
              disabled={loading}
            >
              {loading ? (
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              ) : (
                <RefreshCw className="h-3.5 w-3.5" />
              )}
            </Button>
          </div>
        </div>

        {/* File list + file preview */}
        <div className="flex min-h-0 flex-1">
          {/* File list */}
          <div className="min-w-0 flex-1 overflow-auto">
            {error ? (
              <div className="p-4 text-sm text-destructive">{error}</div>
            ) : entries.length === 0 && !loading ? (
              <div className="p-4 text-sm text-muted-foreground">
                {t("common.empty")}
              </div>
            ) : (
              <div className="divide-y">
                {entries.map((entry) => (
                  <button
                    key={entry.name}
                    type="button"
                    className={cn(
                      "flex w-full items-center gap-2 px-4 py-1.5 text-left text-sm transition-colors hover:bg-sky-500/[0.06]",
                      selectedFile?.endsWith(entry.name) && "bg-sky-500/[0.08]",
                    )}
                    onClick={() => handleEntryClick(entry)}
                  >
                    {entry.is_dir ? (
                      <Folder className="h-4 w-4 shrink-0 text-sky-500" />
                    ) : (
                      <FileText className="h-4 w-4 shrink-0 text-muted-foreground" />
                    )}
                    <span className="min-w-0 flex-1 truncate font-mono text-xs">
                      {entry.name}
                    </span>
                    <span className="shrink-0 text-[0.625rem] text-muted-foreground">
                      {formatSize(entry.size)}
                    </span>
                    <span className="shrink-0 font-mono text-[0.625rem] text-muted-foreground">
                      {entry.permissions}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>

          {/* File preview panel */}
          {selectedFile && (
            <div className="flex w-[400px] shrink-0 flex-col border-l">
              <div className="border-b px-3 py-2">
                <div className="truncate font-mono text-xs font-semibold">
                  {selectedFile}
                </div>
              </div>
              <div className="min-h-0 flex-1 overflow-auto p-3">
                {fileLoading ? (
                  <div className="flex items-center justify-center py-8">
                    <Loader2 className="h-5 w-5 animate-spin text-muted-foreground" />
                  </div>
                ) : (
                  <pre className="whitespace-pre-wrap break-all font-mono text-xs">
                    {fileContent}
                  </pre>
                )}
              </div>
            </div>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
