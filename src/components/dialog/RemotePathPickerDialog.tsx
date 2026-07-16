import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  MdArrowUpward,
  MdCheck,
  MdFolder,
  MdHome,
  MdInsertDriveFile,
  MdRefresh,
} from "react-icons/md";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { getErrorMessage } from "@/lib/errors";
import { invoke } from "@/lib/invoke";
import { cn } from "@/lib/utils";
import type { FileEntry } from "@/types/global";

interface RemotePathPickerDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  sessionId: string;
  /** "dir" = select a directory, "file" = select a file */
  mode: "dir" | "file";
  title?: string;
  onConfirm: (path: string) => void;
}

function joinPath(parent: string, name: string): string {
  if (parent === "/") return `/${name}`;
  return `${parent}/${name}`;
}

function parentOf(path: string): string {
  if (path === "/" || !path) return "/";
  const parts = path.split("/").filter(Boolean);
  if (parts.length <= 1) return "/";
  return `/${parts.slice(0, -1).join("/")}`;
}

export default function RemotePathPickerDialog({
  open,
  onOpenChange,
  sessionId,
  mode,
  title,
  onConfirm,
}: RemotePathPickerDialogProps) {
  const { t } = useTranslation();
  const [path, setPath] = useState("/");
  const [entries, setEntries] = useState<FileEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedName, setSelectedName] = useState<string | null>(null);
  const [manualInput, setManualInput] = useState("/");

  const loadDir = useCallback(
    async (dirPath: string) => {
      if (!sessionId) return;
      setLoading(true);
      setError(null);
      setSelectedName(null);
      try {
        const result = await invoke<FileEntry[]>("list_remote_dir", {
          sessionId,
          path: dirPath,
        });
        setEntries(result);
        setPath(dirPath);
        setManualInput(dirPath);
      } catch (err) {
        setError(getErrorMessage(err));
        setEntries([]);
      } finally {
        setLoading(false);
      }
    },
    [sessionId],
  );

  useEffect(() => {
    if (open) {
      void loadDir("/");
    }
  }, [open, loadDir]);

  const sorted = useMemo(() => {
    return [...entries].sort((a, b) => {
      if (a.is_dir !== b.is_dir) return a.is_dir ? -1 : 1;
      return a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
    });
  }, [entries]);

  const goUp = () => {
    const parent = parentOf(path);
    if (parent !== path) void loadDir(parent);
  };

  const goHome = () => void loadDir("/");

  const refresh = () => void loadDir(path);

  const handleClick = (entry: FileEntry) => {
    setSelectedName(entry.name);
    if (entry.is_dir) {
      void loadDir(joinPath(path, entry.name));
    }
  };

  const handleConfirm = () => {
    if (mode === "dir") {
      onConfirm(manualInput || path);
    } else {
      // file mode: need a selected file
      if (selectedName) {
        onConfirm(joinPath(path, selectedName));
      } else {
        toast.error(t("filePicker.noFileSelected"));
      }
    }
    onOpenChange(false);
  };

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
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-[min(640px,calc(100vw-2rem))] sm:max-w-[640px] p-0 gap-0">
        <DialogHeader className="px-4 py-3 border-b">
          <DialogTitle className="text-sm">
            {title || (mode === "dir" ? t("filePicker.selectDir") : t("filePicker.selectFile"))}
          </DialogTitle>
          <DialogDescription className="sr-only">{t("filePicker.description")}</DialogDescription>
        </DialogHeader>

        {/* Toolbar */}
        <div className="flex items-center gap-1 border-b px-2 py-1.5">
          <Button variant="ghost" size="icon" className="h-7 w-7" onClick={goUp}>
            <MdArrowUpward className="h-4 w-4" />
          </Button>
          <Button variant="ghost" size="icon" className="h-7 w-7" onClick={goHome}>
            <MdHome className="h-4 w-4" />
          </Button>
          <Button
            variant="ghost"
            size="icon"
            className="h-7 w-7"
            onClick={refresh}
            disabled={loading}
          >
            <MdRefresh className={cn("h-4 w-4", loading && "animate-spin")} />
          </Button>
        </div>

        {/* Breadcrumbs */}
        <div className="flex items-center gap-0.5 overflow-x-auto border-b px-3 py-1">
          {breadcrumbs.map((crumb, idx) => (
            <div key={crumb.path} className="flex items-center gap-0.5">
              {idx > 0 && <span className="text-xs text-muted-foreground">/</span>}
              <button
                type="button"
                className="rounded px-1 py-0.5 text-xs hover:bg-accent"
                onClick={() => void loadDir(crumb.path)}
              >
                {crumb.name}
              </button>
            </div>
          ))}
        </div>

        {/* File list */}
        <div className="max-h-[300px] min-h-[200px] overflow-y-auto">
          {loading ? (
            <div className="flex items-center justify-center py-8 text-xs text-muted-foreground">
              {t("common.loading")}
            </div>
          ) : error ? (
            <div className="p-4 text-sm text-destructive">{error}</div>
          ) : sorted.length === 0 ? (
            <div className="p-4 text-center text-xs text-muted-foreground">
              {t("fileExplorer.emptyDirectory")}
            </div>
          ) : (
            sorted.map((entry) => {
              const isSelected = mode === "file" && !entry.is_dir && selectedName === entry.name;
              const isDir = entry.is_dir;
              return (
                <div
                  key={entry.name}
                  className={cn(
                    "flex cursor-pointer items-center gap-2 border-b px-3 py-1.5 transition-colors",
                    isSelected ? "bg-primary/10" : "hover:bg-sky-500/[0.06]",
                  )}
                  style={{ borderColor: "var(--df-border)" }}
                  onClick={() => handleClick(entry)}
                >
                  {isDir ? (
                    <MdFolder className="h-4 w-4 shrink-0 text-blue-400" />
                  ) : (
                    <MdInsertDriveFile className="h-4 w-4 shrink-0 text-muted-foreground" />
                  )}
                  <span className="truncate font-mono text-xs">{entry.name}</span>
                </div>
              );
            })
          )}
        </div>

        {/* Manual path input */}
        <div className="border-b px-4 py-2">
          <Input
            className="h-8 font-mono text-xs"
            value={manualInput}
            onChange={(e) => setManualInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                void loadDir(manualInput);
              }
            }}
            placeholder="/path/to/directory"
          />
        </div>

        <DialogFooter className="px-4 py-3">
          <Button variant="outline" size="sm" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button size="sm" onClick={handleConfirm} disabled={mode === "file" && !selectedName}>
            <MdCheck className="mr-1 h-4 w-4" />
            {t("common.confirm")}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
