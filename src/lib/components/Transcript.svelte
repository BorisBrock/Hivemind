<script lang="ts">
  import { tick } from "svelte";
  import type { TicketEvent } from "$lib/app.svelte";
  import { formatDuration } from "$lib/duration";
  import CopyButton from "./CopyButton.svelte";
  import Markdown from "./Markdown.svelte";

  let {
    events,
    cwd,
    working = false,
    timestamps = true,
    onoption,
  }: {
    events: TicketEvent[];
    /** Folder the agent works in; paths in its messages are relative to it. */
    cwd?: string;
    /** The agent is running; shows a live indicator at the end. */
    working?: boolean;
    /** Show each entry's local time and the gap to the previous entry. */
    timestamps?: boolean;
    /** Clicking an answer option of the agent's open question. */
    onoption?: (option: string) => void;
  } = $props();

  type Data = TicketEvent["data"];
  type ToolResult = Extract<Data, { kind: "tool_result" }>;
  type Item = { event: TicketEvent; result?: ToolResult };

  // Attach each tool result to its tool call, so a call and its output show as one item.
  const items = $derived.by(() => {
    const out: Item[] = [];
    const calls = new Map<string, Item>();
    for (const event of events) {
      const d = event.data;
      if (d.kind === "tool_result" && calls.has(d.toolUseId)) {
        calls.get(d.toolUseId)!.result = d;
        continue;
      }
      const item: Item = { event };
      if (d.kind === "tool_use") calls.set(d.id, item);
      out.push(item);
    }
    return out;
  });
  // Only the newest question is still open for answers.
  const lastQuestionId = $derived(events.findLast((e) => e.data.kind === "question")?.id);

  let scroller: HTMLDivElement;
  let pinned = true; // follow new output while the user is at the bottom
  $effect(() => {
    void items.length;
    if (pinned) tick().then(() => scroller?.scrollTo({ top: scroller.scrollHeight }));
  });

  function onscroll() {
    pinned = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 40;
  }

  // Previews load late and push the end of the transcript down.
  function onloadcapture() {
    if (pinned) scroller.scrollTo({ top: scroller.scrollHeight });
  }

  const formatTokens = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : `${n}`);

  const pad2 = (n: number) => String(n).padStart(2, "0");

  // Local time of an event; events not from today also get their date.
  function formatTime(iso: string): string {
    const d = new Date(iso);
    const time = `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
    const now = new Date();
    const sameDay =
      d.getFullYear() === now.getFullYear() &&
      d.getMonth() === now.getMonth() &&
      d.getDate() === now.getDate();
    return sameDay ? time : `${pad2(d.getDate())}.${pad2(d.getMonth() + 1)}. ${time}`;
  }

  // Live duration as mm:ss, or h:mm:ss past an hour.
  function formatClock(ms: number): string {
    const s = Math.max(0, Math.floor(ms / 1000));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    return h ? `${h}:${pad2(m)}:${pad2(s % 60)}` : `${pad2(m)}:${pad2(s % 60)}`;
  }

  // Ticks once a second while the agent works; drives the live times in the indicator below.
  let now = $state(Date.now());
  $effect(() => {
    if (!working) return;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  // The current run started with the user's last prompt; idle time counts from the newest event.
  const runStartAt = $derived(
    events.findLast((e) => e.data.kind === "user_prompt")?.createdAt ?? events[0]?.createdAt,
  );
  const lastEventAt = $derived(events.at(-1)?.createdAt);
  const elapsedMs = $derived(runStartAt ? now - new Date(runStartAt).getTime() : 0);
  const idleMs = $derived(lastEventAt ? now - new Date(lastEventAt).getTime() : 0);
  const IDLE_WARN_MS = 2 * 60_000;
  const IDLE_DANGER_MS = 5 * 60_000;
</script>

{#snippet code(text: string, classes: string)}
  <div class="code-block">
    <pre class={classes}>{text}</pre>
    <CopyButton {text} />
  </div>
{/snippet}

<div bind:this={scroller} {onscroll} {onloadcapture} class="h-full space-y-3 overflow-y-auto pr-1">
  {#each items as { event, result }, i (event.id)}
    {@const d = event.data}
    {@const time = formatTime(event.createdAt)}
    {@const gap =
      i > 0 ? new Date(event.createdAt).getTime() - new Date(items[i - 1].event.createdAt).getTime() : 0}
    <!-- Gaps under a minute are normal agent pace; only real pauses get a delta. -->
    {@const delta = gap >= 60_000 ? `+${formatDuration(gap)}` : ""}
    {@const stamp = delta ? `${time} · ${delta}` : time}
    {#if d.kind === "user_prompt"}
      <div class="message-block rounded-lg border border-(--project)/40 bg-(--project)/8 p-3">
        <div class="mb-1 text-[11px] font-semibold tracking-wider text-project uppercase">
          You{#if timestamps}
            <span class="font-normal tracking-normal text-muted normal-case">· {stamp}</span>{/if}
        </div>
        <Markdown source={d.text} />
        <CopyButton text={d.text} />
      </div>
    {:else if d.kind === "assistant_text"}
      <!-- Right padding keeps the first line clear of the copy button. -->
      <div class="message-block pr-8 pl-1">
        {#if timestamps}
          <div class="mb-0.5 text-[10px] text-muted">{stamp}</div>
        {/if}
        <Markdown source={d.text} {cwd} />
        <CopyButton text={d.text} />
      </div>
    {:else if d.kind === "thinking"}
      <details class="px-1 text-sm text-muted">
        <summary class="cursor-pointer select-none">Thinking…</summary>
        <div class="code-block mt-1">
          <div class="border-l-2 border-line pr-8 pl-3 whitespace-pre-wrap">{d.text}</div>
          <CopyButton text={d.text} />
        </div>
      </details>
    {:else if d.kind === "tool_use"}
      <details class="group rounded-md border border-line bg-raised text-sm">
        <summary class="flex cursor-pointer items-center gap-2 px-3 py-1.5 select-none">
          <span class="rounded bg-surface px-1.5 py-0.5 font-mono text-[11px] text-accent">{d.name}</span>
          <span class="min-w-0 flex-1 truncate font-mono text-xs text-muted">{d.summary}</span>
          {#if result?.isError}
            <span class="text-xs text-danger">failed</span>
          {:else if !result}
            <span class="text-xs text-muted">…</span>
          {/if}
          {#if timestamps}
            <span class="text-[10px] text-muted">{stamp}</span>
          {/if}
        </summary>
        <div class="space-y-2 border-t border-line p-3">
          {@render code(d.input, "overflow-x-auto font-mono text-xs whitespace-pre-wrap text-muted")}
          {#if result}
            {@render code(
              result.content || "(no output)",
              `max-h-64 overflow-auto rounded bg-surface p-2 font-mono text-xs whitespace-pre-wrap ${result.isError ? "text-danger" : ""}`,
            )}
          {/if}
        </div>
      </details>
    {:else if d.kind === "tool_result"}
      {#if timestamps}
        <div class="text-[10px] text-muted">{stamp}</div>
      {/if}
      {@render code(d.content, "rounded bg-raised p-2 font-mono text-xs whitespace-pre-wrap")}
    {:else if d.kind === "question"}
      <div class="message-block rounded-lg border-2 border-accent/60 bg-accent/10 p-3">
        <div class="mb-1 text-[11px] font-semibold tracking-wider text-accent uppercase">
          The agent asks{#if timestamps}
            <span class="font-normal tracking-normal text-muted normal-case">· {stamp}</span>{/if}
        </div>
        <Markdown source={d.question} {cwd} />
        {#if d.options.length}
          <div class="mt-2 flex flex-wrap gap-2">
            {#each d.options as option (option)}
              <button
                class="rounded-full border border-accent/60 px-3 py-1 text-sm hover:bg-accent hover:text-bg disabled:opacity-50 disabled:hover:bg-transparent disabled:hover:text-fg"
                disabled={!onoption || event.id !== lastQuestionId}
                onclick={() => onoption?.(option)}
              >
                {option}
              </button>
            {/each}
          </div>
        {/if}
        <CopyButton text={d.question} />
      </div>
    {:else if d.kind === "turn_result"}
      <div class="flex items-center gap-3 text-[11px] text-muted" class:text-danger={d.isError}>
        <span class="h-px flex-1 bg-line"></span>
        {d.isError ? "Turn failed" : "Turn finished"}{#if timestamps}
          · {stamp}{/if} · {formatDuration(d.durationMs)} ·
        {formatTokens(d.inputTokens)} in / {formatTokens(d.outputTokens)} out
        {#if d.costUsd}· ${d.costUsd.toFixed(2)}{/if}
        <span class="h-px flex-1 bg-line"></span>
      </div>
    {:else if d.kind === "error"}
      <div class="rounded-lg border border-danger/50 bg-danger/10 p-3 text-sm">
        <div class="mb-1 text-[11px] font-semibold tracking-wider text-danger uppercase">
          Error{#if timestamps}
            <span class="font-normal tracking-normal text-muted normal-case">· {stamp}</span>{/if}
        </div>
        {@render code(d.message, "font-mono text-xs whitespace-pre-wrap")}
      </div>
    {:else if d.kind === "system"}
      <div class="text-center text-xs text-muted">
        {d.message}{#if timestamps}
          · {stamp}{/if}
      </div>
    {/if}
  {/each}

  {#if working}
    <div
      class={[
        "flex items-center gap-2 px-1 text-sm",
        idleMs >= IDLE_DANGER_MS ? "text-danger" : idleMs >= IDLE_WARN_MS ? "text-warning" : "text-muted",
      ]}
    >
      <span class="size-2 animate-pulse rounded-full bg-(--project)"></span>
      Agent is working… · {formatClock(elapsedMs)}{#if idleMs >= IDLE_WARN_MS}
        · no output for {formatClock(idleMs)}{/if}
    </div>
  {/if}
</div>
