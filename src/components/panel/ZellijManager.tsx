import {
  Loader2,
  Play,
  Plus,
  RefreshCw,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import PanelHeader from "@/components/layout/PanelHeader";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useApp } from "@/context/AppContext";
import { getErrorMessage } from "@/lib/errors";
import { invoke } from "@/lib/invoke";
import { buildTerminalCommandInput, sendSessionInput } from "@/lib/sessionInput";
import { getTerminalContextProvider } from "@/lib/terminalContext";
import { cn } from "@/lib/utils";
import type { ZellijOverview, ZellijSession } from "@/types/global";

const MAX_CONSECUTIVE_FAILURES = 3;
const ROW_HEIGHT = 56;

interface ZellijManagerProps {
  activeSessionId: string | null;
}

function shellQuote(s: string): string {
  if (/^[A-Za-z0-9_@%:/+=.,-]+$/.test(s)) return s;
  return `"${s.replace(/["$`\\]/g, "\\$&")}"`;
}

export default function ZellijManager({ activeSessionId }: ZellijManagerProps) {
  const { t } = useTranslation();
  const { appSettings } = useApp();
  const [overview, setOverview] = useState<ZellijOverview | null>(null);
  const [error, setError] = useState(false);
  const [query, setQuery] = useState("");
  const [isManualRefreshing, setIsManualRefreshing] = useState(false);
  const [pendingOps, setPendingOps] = useState<Set<string>>(() => new Set());
  const [showNewSession, setShowNewSession] = useState(false);
  const [newSessionName, setNewSessionName] = useState("");
  const pollRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const fetchingRef = useRef(false);
  const failCountRef = useRef(0);

  const pollIntervalMs = Math.max(3, appSettings.ui.zellij_manager_interval ?? 10) * 1000;

  const fetchOverview = useCallback(async (sessionId: string, manual = false) => {
    if (fetchingRef.current) return;
    fetchingRef.current = true;
    if (manual) setIsManualRefreshing(true);

    try {
      const data = await invoke<ZellijOverview>("get_remote_zellij_overview", { sessionId });
      setOverview(data);
      setError(false);
      failCountRef.current = 0;
    } catch {
      failCountRef.current += 1;
      setError(true);
      if (failCountRef.current >= MAX_CONSECUTIVE_FAILURES) {
        setOverview(null);
      }
    } finally {
      fetchingRef.current = false;
      if (manual) setIsManualRefreshing(false);
    }
  }, []);

  // Polling effect
  useEffect(() => {
    if (!activeSessionId) {
      setOverview(null);
      setError(false);
      return;
    }

    fetchOverview(activeSessionId);
    pollRef.current = setInterval(() => {
      fetchOverview(activeSessionId);
    }, pollIntervalMs);

    return () => {
      if (pollRef.current) clearInterval(pollRef.current);
    };
  }, [activeSessionId, fetchOverview, pollIntervalMs]);

  const executeTerminalCommand = useCallback(
    async (command: string) => {
      if (!activeSessionId) return;
      try {
        const provider = getTerminalContextProvider(activeSessionId);
        provider?.focus();
        if (provider?.executeCommand) {
          await provider.executeCommand(command);
        } else {
          await sendSessionInput(activeSessionId, buildTerminalCommandInput(command), {
            preview: { kind: "reset" },
            registerSubmission: command,
          });
        }
        toast.success(t("zellijManager.commandSent"));
      } catch (err) {
        toast.error(getErrorMessage(err));
      }
    },
    [activeSessionId, t],
  );

  const handleAttach = useCallback(
    (session: ZellijSession) => {
      executeTerminalCommand(`zellij attach ${shellQuote(session.name)}`);
    },
    [executeTerminalCommand],
  );

  const handleKill = useCallback(
    async (session: ZellijSession) => {
      if (!activeSessionId) return;
      setPendingOps((prev) => new Set(prev).add(session.name));
      try {
        await invoke("zellij_kill_session", {
          sessionId: activeSessionId,
          sessionName: session.name,
        });
        toast.success(t("zellijManager.sessionKilled", { name: session.name }));
        await fetchOverview(activeSessionId, true);
      } catch (err) {
        toast.error(getErrorMessage(err));
      } finally {
        setPendingOps((prev) => {
          const next = new Set(prev);
          next.delete(session.name);
          return next;
        });
      }
    },
    [activeSessionId, fetchOverview, t],
  );

  const handleDelete = useCallback(
    async (session: ZellijSession) => {
      if (!activeSessionId) return;
      setPendingOps((prev) => new Set(prev).add(session.name));
      try {
        await invoke("zellij_delete_session", {
          sessionId: activeSessionId,
          sessionName: session.name,
        });
        toast.success(t("zellijManager.sessionDeleted", { name: session.name }));
        await fetchOverview(activeSessionId, true);
      } catch (err) {
        toast.error(getErrorMessage(err));
      } finally {
        setPendingOps((prev) => {
          const next = new Set(prev);
          next.delete(session.name);
          return next;
        });
      }
    },
    [activeSessionId, fetchOverview, t],
  );

  const handleCreateSession = useCallback(() => {
    const name = newSessionName.trim();
    if (name) {
      executeTerminalCommand(`zellij -s ${shellQuote(name)}`);
    } else {
      executeTerminalCommand("zellij");
    }
    setShowNewSession(false);
    setNewSessionName("");
  }, [executeTerminalCommand, newSessionName]);

  const filteredSessions = overview?.sessions.filter((s) =>
    s.name.toLowerCase().includes(query.toLowerCase()),
  );

  const runningCount = overview?.sessions.filter((s) => s.running).length ?? 0;

  // ── Render ────────────────────────────────────────────────────────────────

  if (!activeSessionId) {
    return (
      <div className="flex h-full flex-col">
        <PanelHeader
          title={t("zellijManager.title")}
          />
        <div className="flex flex-1 items-center justify-center p-4 text-center text-sm text-muted-foreground">
          {t("zellijManager.noSession")}
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col">
      <PanelHeader
        title={t("zellijManager.title")}
        actions={
          <div className="flex items-center gap-1">
            {overview?.available && (
              <Badge variant="secondary" className="text-xs">
                {runningCount}/{overview.sessions.length}
              </Badge>
            )}
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  onClick={() => fetchOverview(activeSessionId, true)}
                  disabled={isManualRefreshing}
                >
                  {isManualRefreshing ? (
                    <Loader2 className="size-4 animate-spin" />
                  ) : (
                    <RefreshCw className="size-4" />
                  )}
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("common.refresh")}</TooltipContent>
            </Tooltip>
            <Tooltip>
              <TooltipTrigger asChild>
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-7"
                  onClick={() => setShowNewSession((v) => !v)}
                >
                  <Plus className="size-4" />
                </Button>
              </TooltipTrigger>
              <TooltipContent>{t("zellijManager.newSession")}</TooltipContent>
            </Tooltip>
          </div>
        }
      />

      {/* New session input */}
      {showNewSession && (
        <div className="flex items-center gap-1 border-b px-2 py-1.5">
          <Input
            value={newSessionName}
            onChange={(e) => setNewSessionName(e.target.value)}
            placeholder={t("zellijManager.newSessionPlaceholder")}
            className="h-7 text-sm"
            onKeyDown={(e) => {
              if (e.key === "Enter") handleCreateSession();
              if (e.key === "Escape") {
                setShowNewSession(false);
                setNewSessionName("");
              }
            }}
            autoFocus
          />
          <Button size="sm" className="h-7 px-2" onClick={handleCreateSession}>
            <Play className="size-3.5" />
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2"
            onClick={() => {
              setShowNewSession(false);
              setNewSessionName("");
            }}
          >
            <X className="size-3.5" />
          </Button>
        </div>
      )}

      {/* Search */}
      {overview?.available && overview.sessions.length > 0 && (
        <div className="border-b px-2 py-1.5">
          <div className="relative">
            <Search className="absolute left-2 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("common.search")}
              className="h-7 pl-7 text-sm"
            />
          </div>
        </div>
      )}

      {/* Content */}
      <div className="min-h-0 flex-1 overflow-auto">
        {!overview?.available && !error && (
          <div className="flex h-full items-center justify-center p-4 text-center text-sm text-muted-foreground">
            {overview ? t("zellijManager.notInstalled") : t("common.loading")}
          </div>
        )}

        {error && !overview && (
          <div className="flex h-full items-center justify-center p-4 text-center text-sm text-destructive">
            {t("zellijManager.fetchError")}
          </div>
        )}

        {overview?.available && filteredSessions && filteredSessions.length === 0 && (
          <div className="flex h-full items-center justify-center p-4 text-center text-sm text-muted-foreground">
            {query ? t("common.noResults") : t("zellijManager.noSessions")}
          </div>
        )}

        {overview?.available && filteredSessions && filteredSessions.length > 0 && (
          <div className="divide-y">
            {filteredSessions.map((session) => (
              <ZellijSessionRow
                key={session.name}
                session={session}
                pending={pendingOps.has(session.name)}
                onAttach={() => handleAttach(session)}
                onKill={() => handleKill(session)}
                onDelete={() => handleDelete(session)}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

// ── Session Row ──────────────────────────────────────────────────────────────

interface ZellijSessionRowProps {
  session: ZellijSession;
  pending: boolean;
  onAttach: () => void;
  onKill: () => void;
  onDelete: () => void;
}

function ZellijSessionRow({
  session,
  pending,
  onAttach,
  onKill,
  onDelete,
}: ZellijSessionRowProps) {
  const { t } = useTranslation();

  return (
    <div
      className={cn(
        "flex items-center gap-2 px-3 hover:bg-accent/50",
        pending && "opacity-50",
      )}
      style={{ height: ROW_HEIGHT }}
    >
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate text-sm font-medium">{session.name}</span>
          <Badge
            variant={session.running ? "default" : "secondary"}
            className={cn(
              "shrink-0 text-[10px]",
              session.running
                ? "bg-green-600/15 text-green-600 dark:text-green-400"
                : "bg-muted text-muted-foreground",
            )}
          >
            {session.running ? t("zellijManager.running") : t("zellijManager.exited")}
          </Badge>
        </div>
        {session.created && (
          <div className="truncate text-xs text-muted-foreground">
            {t("zellijManager.created", { time: session.created })}
          </div>
        )}
      </div>

      <div className="flex shrink-0 items-center">
        {pending ? (
          <Loader2 className="size-4 animate-spin text-muted-foreground" />
        ) : (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon" className="size-7">
                <svg
                  className="size-4"
                  fill="none"
                  viewBox="0 0 24 24"
                  stroke="currentColor"
                  strokeWidth={2}
                >
                  <path
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    d="M12 6h.01M12 12h.01M12 18h.01"
                  />
                </svg>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={onAttach}>
                <Play className="mr-2 size-3.5" />
                {t("zellijManager.attach")}
              </DropdownMenuItem>
              {session.running && (
                <DropdownMenuItem
                  onClick={onKill}
                  className="text-destructive focus:text-destructive"
                >
                  <X className="mr-2 size-3.5" />
                  {t("zellijManager.kill")}
                </DropdownMenuItem>
              )}
              {!session.running && (
                <DropdownMenuItem
                  onClick={onDelete}
                  className="text-destructive focus:text-destructive"
                >
                  <Trash2 className="mr-2 size-3.5" />
                  {t("zellijManager.delete")}
                </DropdownMenuItem>
              )}
              <DropdownMenuSeparator />
              <DropdownMenuItem
                onClick={onAttach}
                className="text-xs text-muted-foreground"
              >
                {t("zellijManager.attachHint")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        )}
      </div>
    </div>
  );
}
