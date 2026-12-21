<script lang="ts">
  import { app } from "$lib/app.svelte";
  import type { UsageWindow, VibeBudget } from "$lib/bindings";
  import Icon from "./Icon.svelte";

  // Usage is only reported while an agent runs; a window whose reset has passed is empty again.
  let now = $state(Date.now());
  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(timer);
  });
  const current = (w?: UsageWindow | null) =>
    w && w.resetsAt && Date.parse(w.resetsAt) <= now ? { ...w, utilization: 0 } : w;

  const limits = $derived(app.usage?.limits);
  const pausedUntil = $derived(
    app.usage?.pausedUntil && Date.parse(app.usage.pausedUntil) > now ? app.usage.pausedUntil : null,
  );
  const windows = $derived(
    [
      { label: "Session", hint: "Claude's 5-hour usage window", window: current(limits?.fiveHour) },
      { label: "Week", hint: "Claude's 7-day usage window", window: current(limits?.sevenDay) },
    ].filter((w) => w.window),
  );
  // Vibe's monthly allowance is read periodically, not reported by a run; a reset
  // that has passed means the new month started, so the gauge is empty again.
  const vibe = $derived.by(() => {
    const b: VibeBudget | null | undefined = app.usage?.vibeBudget;
    return b && b.resetsAt && Date.parse(b.resetsAt) <= now ? { ...b, utilization: 0 } : (b ?? null);
  });

  const compact = (n: number) =>
    n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : `${n}`;
  const time = (iso?: string | null) =>
    iso
      ? new Date(iso).toLocaleString(undefined, { weekday: "short", hour: "2-digit", minute: "2-digit" })
      : "?";
  const day = (iso?: string | null) =>
    iso
      ? new Date(iso).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" })
      : "?";
</script>

<footer class="flex h-7 shrink-0 items-center gap-4 border-t border-line bg-surface px-3 text-xs text-muted">
  <span class="flex items-center gap-1.5" title="Agents working right now">
    <Icon name="bot" size={13} />
    {app.runningCount} running
  </span>

  {#each windows as { label, hint, window } (label)}
    {@const pct = Math.round((window?.utilization ?? 0) * 100)}
    <span
      class="flex items-center gap-1.5"
      title="{hint}: {pct}% used, resets {time(window?.resetsAt)}. Reported {time(limits?.reportedAt)}."
    >
      {label}
      <span class="h-1.5 w-14 overflow-hidden rounded-full bg-raised">
        <span
          class="block h-full rounded-full"
          class:bg-accent={pct < 80}
          class:bg-danger={pct >= 80}
          style:width="{Math.min(pct, 100)}%"
        ></span>
      </span>
      {pct}%
    </span>
  {/each}

  {#if vibe}
    {@const pct = Math.round((vibe.utilization ?? 0) * 100)}
    {@const left = Math.max(0, 100 - pct)}
    <span
      class="flex items-center gap-1.5"
      title="Vibe Code monthly allowance{vibe.plan ? ` (${vibe.plan})` : ''}: {pct}% used, resets {day(
        vibe.resetsAt,
      )}. Reported {time(vibe.reportedAt)}.{vibe.payg
        ? ' Pay-as-you-go is on: usage past 100% is billed.'
        : ''}"
    >
      Vibe
      <span class="h-1.5 w-14 overflow-hidden rounded-full bg-raised">
        <span
          class="block h-full rounded-full"
          class:bg-accent={vibe.payg || pct < 80}
          class:bg-danger={!vibe.payg && pct >= 80}
          style:width="{Math.min(pct, 100)}%"
        ></span>
      </span>
      {left}% left{#if vibe.payg}
        · PAYG{/if}
    </span>
  {/if}

  {#if pausedUntil}
    <span
      class="flex items-center gap-1.5 text-danger"
      title="An agent hit its usage limit. Ready tickets wait and start by themselves when it resets."
    >
      Limit reached · resumes {time(pausedUntil)}
      <button
        class="rounded px-1.5 py-0.5 text-muted hover:bg-raised hover:text-fg"
        title="Start Ready tickets now, e.g. after the limit was raised"
        onclick={() => app.resumeAgents()}
      >
        Resume now
      </button>
    </span>
  {/if}

  {#if app.usage}
    <span title="Summed over all agent turns of the last 7 days">
      7 days: {compact(app.usage.weekInputTokens + app.usage.weekOutputTokens)} tokens
      {#if app.usage.weekCostUsd}· ${app.usage.weekCostUsd.toFixed(2)}{/if}
    </span>
  {/if}

  {#if app.error}
    <span class="truncate text-danger" title={app.error}>{app.error}</span>
  {/if}

  <button
    class="ml-auto flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-raised hover:text-fg"
    title="Deleted and closed tickets"
    onclick={() => (app.trashOpen = true)}
  >
    <Icon name="trash" size={13} /> Trash
    {#if app.trash.length}<span class="rounded-full bg-raised px-1.5">{app.trash.length}</span>{/if}
  </button>
  <button
    class="flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-raised hover:text-fg"
    title="Settings"
    onclick={() => (app.settingsOpen = true)}
  >
    <Icon name="settings" size={13} /> Settings
  </button>
</footer>
