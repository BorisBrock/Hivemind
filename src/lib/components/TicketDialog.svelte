<script lang="ts">
  import { untrack } from "svelte";
  import { app, COLUMNS, type TicketDialogState } from "$lib/app.svelte";
  import { pastedImages } from "$lib/attachments";
  import { confirm } from "$lib/confirm.svelte";
  import { formatDuration } from "$lib/duration";
  import { projectColor } from "$lib/theme";
  import CopyButton from "./CopyButton.svelte";
  import ImageStrip from "./ImageStrip.svelte";
  import Markdown from "./Markdown.svelte";
  import MarkdownEditor from "./MarkdownEditor.svelte";
  import Modal from "./Modal.svelte";
  import ModelPicker from "./ModelPicker.svelte";
  import Transcript from "./Transcript.svelte";

  let { dialog }: { dialog: TicketDialogState } = $props();

  app.error = null;
  /** Board tickets and, opened from the trash, trashed ones (read-only). */
  const findTicket = (id: number) =>
    app.tickets.find((t) => t.id === id) ?? app.trash.find((t) => t.id === id);
  const ticket = $derived(dialog.mode === "view" ? findTicket(dialog.ticketId) : undefined);
  const trashed = $derived(!!ticket?.archivedAt);
  const visibleProjects = app.projects.filter((p) => !p.hidden);

  // Draft values, seeded once from the ticket (or defaults for a new one).
  const initial = untrack(() => ({
    ticket: dialog.mode === "view" ? findTicket(dialog.ticketId) : undefined,
    projectId: dialog.mode === "create" ? dialog.projectId : undefined,
  }));
  const lastProjectId = visibleProjects.some((p) => p.id === app.lastTicketProjectId)
    ? app.lastTicketProjectId
    : undefined;
  let projectId = $state(
    initial.ticket?.projectId ?? initial.projectId ?? lastProjectId ?? visibleProjects[0]?.id,
  );
  let title = $state(initial.ticket?.title ?? "");
  let body = $state(initial.ticket?.body ?? "");
  let parallel = $state(initial.ticket?.parallel ?? false);

  /** The agent that will run the ticket: a session continues with its own agent. */
  const agent = $derived(ticket?.agentSessionId && ticket.agent ? ticket.agent : app.settings.agent);
  /** The ticket's model, if it was picked for the agent that will run it. */
  const savedModel = $derived(ticket?.modelAgent === agent ? (ticket?.model ?? null) : null);
  /** Model draft while the prompt is editable; otherwise a pick is saved right away. */
  let model = $state<string | null>(untrack(() => savedModel));

  /** Title used when the title field is left empty: the body's first line, minus Markdown. */
  const fallbackTitle = $derived.by(() => {
    const line = body
      .split("\n")
      .map((l) =>
        l
          .replace(/^\s*(#{1,6}\s+|>\s*|[-*+]\s+(\[[ xX]\]\s+)?|\d+[.)]\s+)*/, "")
          .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
          .replace(/[*_`~]/g, "")
          .replace(/\s+/g, " ")
          .trim(),
      )
      .find((l) => l);
    if (!line || line.length <= 60) return line ?? "";
    const cut = line.slice(0, 60);
    const space = cut.lastIndexOf(" ");
    return `${space > 30 ? cut.slice(0, space) : cut}…`;
  });
  const effectiveTitle = $derived(title.trim() || fallbackTitle);

  /** A Done or cancelled ticket back in Planning: it keeps its session; the user writes feedback. */
  const followUp = $derived(ticket?.status === "planning" && !!ticket.agentSessionId && !trashed);
  const editable = $derived(
    dialog.mode === "create" || (ticket?.status === "planning" && !trashed && !followUp),
  );
  /** Feedback draft for a follow-up; it becomes the next prompt of the same session. */
  let feedback = $state(untrack(() => initial.ticket?.pendingPrompt ?? ""));
  const feedbackDirty = $derived(followUp && feedback.trim() !== (ticket?.pendingPrompt ?? ""));
  const project = $derived(projectId !== undefined ? app.projectsById.get(projectId) : undefined);
  const statusLabel = $derived(
    trashed ? "In the trash" : COLUMNS.find((c) => c.status === ticket?.status)?.label,
  );
  const dirty = $derived(
    !!ticket &&
      (title !== ticket.title ||
        body !== ticket.body ||
        parallel !== ticket.parallel ||
        model !== savedModel),
  );
  const modelChoice = $derived(model ? { agent, model } : null);

  async function pickModel(picked: string | null) {
    model = picked;
    if (ticket && !editable) {
      const saved = await app.updateTicket(ticket.id, { model: modelChoice });
      if (!saved) model = savedModel;
    }
  }

  const transcript = $derived(ticket ? app.transcripts[ticket.id] : undefined);
  $effect(() => {
    const id = ticket?.id;
    if (id !== undefined) untrack(() => app.loadTranscript(id));
  });

  // Processing time: summed turn durations, and wall-clock from the first prompt to the last turn.
  const processing = $derived.by(() => {
    let agentMs = 0;
    let turns = 0;
    let firstAt: string | undefined;
    let lastAt: string | undefined;
    for (const e of transcript ?? []) {
      if (e.data.kind === "user_prompt" && !firstAt) firstAt = e.createdAt;
      if (e.data.kind === "turn_result") {
        agentMs += e.data.durationMs;
        turns++;
        lastAt = e.createdAt;
      }
    }
    if (!turns || !lastAt) return null;
    firstAt ??= transcript?.[0]?.createdAt;
    if (!firstAt) return null;
    return { agentMs, totalMs: new Date(lastAt).getTime() - new Date(firstAt).getTime() };
  });

  /** Reply to a waiting agent, a message to a working one, or the comment when sending a
   *  Done ticket back. */
  let message = $state("");
  let sending = $state(false);
  const canMessage = $derived(
    !trashed &&
      (ticket?.status === "needs_input" || ticket?.status === "done" || ticket?.status === "in_progress"),
  );

  const close = () => (app.ticketDialog = null);

  // Height of the message / feedback box, adjustable with the splitter above it. A per-machine
  // layout preference, so it lives in localStorage (like the sidebar width).
  const INPUT_KEY = "ticketInputHeight";
  const INPUT_DEFAULT = 96;
  const INPUT_MIN = 64;
  /** Space the transcript above keeps at least, so the box can't swallow it entirely. */
  const ABOVE_MIN = 120;
  let content = $state<HTMLElement>();
  let inputHeight = $state(Number(localStorage.getItem(INPUT_KEY)) || INPUT_DEFAULT);
  let resizing = $state(false);
  let dragStart = { y: 0, height: 0 };

  /** The tallest the box may get: everything else in the dialog keeps its size. */
  function maxInputHeight() {
    const box = content?.querySelector<HTMLElement>("[data-resizable-input]");
    const above = content?.querySelector<HTMLElement>("[data-above-input]");
    if (!box || !above) return Infinity;
    return Math.max(INPUT_MIN, box.offsetHeight + above.offsetHeight - ABOVE_MIN);
  }

  function setInputHeight(h: number) {
    inputHeight = Math.round(Math.max(INPUT_MIN, Math.min(maxInputHeight(), h)));
    localStorage.setItem(INPUT_KEY, String(inputHeight));
  }

  function onSplitterDown(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    dragStart = { y: e.clientY, height: inputHeight };
    resizing = true;
  }

  function onSplitterMove(e: PointerEvent) {
    if (resizing) setInputHeight(dragStart.height + dragStart.y - e.clientY);
  }

  function onSplitterKey(e: KeyboardEvent) {
    const step = e.shiftKey ? 64 : 16;
    if (e.key === "ArrowUp") setInputHeight(inputHeight + step);
    else if (e.key === "ArrowDown") setInputHeight(inputHeight - step);
    else if (e.key === "Home") setInputHeight(INPUT_MIN);
    else if (e.key === "End") setInputHeight(Infinity);
    else return;
    e.preventDefault();
  }

  /** Anything typed that would be lost by closing without saving. */
  const unsaved = $derived(
    (dialog.mode === "create" ? !!(title.trim() || body.trim()) : editable && dirty) ||
      feedbackDirty ||
      !!message.trim(),
  );

  /** Asks before discarding unsaved input; true if it's fine to close. */
  async function confirmDiscard() {
    if (!unsaved) return true;
    return confirm({
      title: "Unsaved changes",
      message:
        dialog.mode === "create"
          ? "Discard this new ticket? What you've written so far is lost."
          : "Discard your unsaved changes?",
      okLabel: "Discard",
      cancelLabel: "Keep editing",
      danger: true,
    });
  }

  async function cancelCreate() {
    if (await confirmDiscard()) close();
  }

  async function send(text = message) {
    if (!ticket || !text.trim()) return;
    sending = true;
    const sendingBack = ticket.status === "done";
    const ok = sendingBack
      ? await app.sendBackToReady(ticket.id, text)
      : await app.replyToTicket(ticket.id, text);
    sending = false;
    if (!ok) return;
    message = "";
    // A Done ticket sent back to Ready has left the user's hands; get out of the way.
    if (sendingBack) close();
  }

  /** Pasting an image into the reply inserts a link to it at the cursor. */
  function pasteIntoMessage(e: ClipboardEvent) {
    const input = e.currentTarget as HTMLTextAreaElement;
    const { selectionStart, selectionEnd } = input;
    pastedImages(e)?.then((text) => {
      if (!text) return;
      message = message.slice(0, selectionStart) + text + message.slice(selectionEnd);
      const cursor = selectionStart + text.length;
      requestAnimationFrame(() => input.setSelectionRange(cursor, cursor));
    });
  }

  /** Only Claude Code and Mistral Vibe sessions can be compacted. */
  const canCompact = $derived(!!ticket?.agentSessionId && ticket.agent !== "opencode" && !trashed);
  let compacting = $state(false);

  async function compact() {
    if (!ticket) return;
    compacting = true;
    await app.compactTicket(ticket.id);
    compacting = false;
  }

  async function cancel() {
    if (!ticket) return;
    const confirmed = await confirm({
      title: "Cancel agent",
      message: `Stop the agent working on "${ticket.title}"? The ticket goes back to Planning with its transcript and session: write feedback there to continue. Changes the agent already made to files stay.`,
      okLabel: "Stop agent",
      cancelLabel: "Keep running",
      kind: "question",
      danger: true,
    });
    if (confirmed) await app.cancelTicket(ticket.id);
  }

  /** Creates or saves the ticket; optionally sends it to Ready afterwards. */
  async function save(sendToReady: boolean) {
    let saved;
    if (dialog.mode === "create") {
      if (projectId === undefined) return;
      saved = await app.createTicket({
        projectId,
        title: effectiveTitle,
        body,
        parallel,
        model: modelChoice,
      });
      if (saved) app.lastTicketProjectId = projectId;
    } else if (ticket) {
      saved = dirty
        ? await app.updateTicket(ticket.id, { title: effectiveTitle, body, parallel, model: modelChoice })
        : ticket;
    }
    if (!saved) return;
    if (sendToReady && !(await app.moveTicket(saved.id, "ready"))) return;
    close();
  }

  /** Ctrl+S saves, Ctrl+Enter saves and sends to Ready (while the ticket is editable). */
  function editorShortcut(e: KeyboardEvent) {
    if (!editable || !(e.ctrlKey || e.metaKey)) return;
    if (e.key.toLowerCase() === "s" && (dialog.mode === "create" || dirty)) {
      e.preventDefault();
      e.stopPropagation();
      save(false);
    } else if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      save(true);
    }
  }

  async function move(to: "planning") {
    if (ticket && (await app.moveTicket(ticket.id, to))) close();
  }

  /** Done → Planning; a comment typed so far is kept as the feedback draft. */
  async function backToPlanning() {
    if (!ticket || !(await app.moveTicket(ticket.id, "planning"))) return;
    if (message.trim() && !(await app.updateTicket(ticket.id, { feedback: message }))) return;
    message = "";
    close();
  }

  /** Saves the feedback of a follow-up; optionally sends it to Ready afterwards. */
  async function saveFeedback(sendToReady: boolean) {
    if (!ticket) return;
    if (feedbackDirty && !(await app.updateTicket(ticket.id, { feedback }))) return;
    if (sendToReady && !(await app.moveTicket(ticket.id, "ready"))) return;
    close();
  }

  /** Ctrl+S saves the feedback, Ctrl+Enter saves it and sends the ticket to Ready. */
  function feedbackShortcut(e: KeyboardEvent) {
    if (!(e.ctrlKey || e.metaKey)) return;
    if (e.key.toLowerCase() === "s") {
      e.preventDefault();
      if (feedbackDirty) saveFeedback(false);
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (feedback.trim()) saveFeedback(true);
    }
  }

  /** Deleting or closing moves the ticket to the trash, so only unsaved input is worth asking about. */
  async function trash() {
    if (ticket && (await confirmDiscard()) && (await app.trashTicket(ticket.id))) close();
  }

  async function deleteForGood() {
    if (!ticket) return;
    const confirmed = await confirm({
      title: "Delete ticket",
      message: `Delete "${ticket.title}" for good? The ticket and its history cannot be restored.`,
      okLabel: "Delete",
      danger: true,
    });
    if (confirmed && (await app.deleteTicket(ticket.id))) close();
  }
</script>

{#snippet modelPicker()}
  <ModelPicker {agent} value={editable ? model : savedModel} onchange={pickModel} />
{/snippet}

{#snippet compactButton()}
  {#if canCompact}
    <button
      class="rounded-md px-3 py-1.5 text-muted hover:bg-raised hover:text-fg disabled:opacity-50"
      disabled={compacting}
      title="Replaces the agent's conversation so far with a summary, so the next turn starts with a smaller context. The ticket returns here afterwards."
      onclick={compact}
    >
      Compact session
    </button>
  {/if}
{/snippet}

{#snippet parallelToggle()}
  <label
    class="flex cursor-pointer items-center gap-2 text-sm text-muted select-none hover:text-fg"
    title="Start as soon as it is Ready, alongside other tickets of this project. Only for tickets that change no files (questions, analysis)."
  >
    <input type="checkbox" class="accent-accent" bind:checked={parallel} />
    Process in parallel
  </label>
{/snippet}

{#snippet inputSplitter()}
  <!-- Sits in the gap above the input box: drag it up to make the box taller. -->
  <!-- A focusable separator with a value is an interactive widget per WAI-ARIA. -->
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div
    role="separator"
    aria-orientation="horizontal"
    aria-label="Resize input box"
    aria-valuenow={inputHeight}
    tabindex="0"
    title="Drag to resize, double-click to reset"
    class="group relative -my-3 flex h-2 shrink-0 cursor-row-resize items-center justify-center outline-none"
    onpointerdown={onSplitterDown}
    onpointermove={onSplitterMove}
    onpointerup={() => (resizing = false)}
    onpointercancel={() => (resizing = false)}
    ondblclick={() => setInputHeight(INPUT_DEFAULT)}
    onkeydown={onSplitterKey}
  >
    <div
      class={[
        "h-1 w-12 rounded-full transition-colors",
        resizing ? "bg-accent" : "bg-line group-hover:bg-accent/60 group-focus-visible:bg-accent/80",
      ]}
    ></div>
  </div>
{/snippet}

<Modal
  title={dialog.mode === "create" ? "New ticket" : (ticket?.title ?? "Ticket")}
  accent={projectColor(project?.colorIndex ?? 9)}
  onclose={close}
  canclose={confirmDiscard}
  wide
>
  <!-- Capture phase, so the editor doesn't take Ctrl+Enter for itself. -->
  <div
    bind:this={content}
    class="flex h-full flex-col gap-4"
    class:select-none={resizing}
    class:cursor-row-resize={resizing}
    style:--project={projectColor(project?.colorIndex ?? 9)}
    onkeydowncapture={editorShortcut}
    role="presentation"
  >
    <div class="flex items-center gap-3">
      {#if dialog.mode === "create"}
        <div class="flex min-w-0 flex-1 flex-wrap items-center gap-2" role="radiogroup" aria-label="Project">
          {#each visibleProjects as p (p.id)}
            {@const selected = p.id === projectId}
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              style:--chip={projectColor(p.colorIndex)}
              class={[
                "flex items-center gap-2 rounded-full border px-3 py-1 text-sm transition-colors",
                selected
                  ? "border-(--chip) bg-(--chip)/15 font-medium text-fg"
                  : "border-line text-muted hover:bg-raised hover:text-fg",
              ]}
              onclick={() => (projectId = p.id)}
            >
              <span class="size-2 rounded-full bg-(--chip)"></span>
              {p.name}
            </button>
          {/each}
        </div>
      {:else}
        <span class="rounded-full bg-(--project)/15 px-2.5 py-0.5 text-xs font-medium text-project">
          {project?.name}
        </span>
        <span class="rounded-full bg-raised px-2.5 py-0.5 text-xs text-muted">{statusLabel}</span>
        {#if processing}
          <span
            class="rounded-full bg-raised px-2.5 py-0.5 text-xs text-muted"
            title="Summed agent turn durations · wall-clock from the first prompt to the last turn end"
          >
            {formatDuration(processing.agentMs)} agent · {formatDuration(processing.totalMs)} total
          </span>
        {/if}
      {/if}
    </div>

    {#if editable}
      <input
        class="w-full border-b border-line bg-transparent pb-2 text-xl font-semibold outline-none focus:border-(--project)"
        bind:value={title}
        placeholder={fallbackTitle || "Ticket title"}
        aria-label="Title"
        data-autofocus={dialog.mode === "create" || undefined}
        spellcheck={false}
      />
      <div
        class="min-h-0 flex-1 rounded-lg border border-line bg-raised px-3 focus-within:border-(--project)"
      >
        <MarkdownEditor
          bind:value={body}
          placeholder="Describe the task for the agent. Markdown is supported; paste images with Ctrl+V."
          autofocus={dialog.mode === "view"}
        />
      </div>
      <ImageStrip text={body} />
    {:else if ticket}
      {#if transcript?.length}
        <div class="min-h-0 flex-1" data-above-input>
          <Transcript
            events={transcript}
            cwd={app.projects.find((p) => p.id === ticket.projectId)?.path}
            working={ticket.status === "in_progress"}
            timestamps={app.settings.transcriptTimestamps !== false}
            onoption={ticket.status === "needs_input" ? send : undefined}
          />
        </div>
      {:else}
        <section class="min-h-0 flex-1 overflow-y-auto" data-above-input>
          <h3 class="mb-2 text-xs font-semibold tracking-wider text-muted uppercase">Prompt</h3>
          <div class="message-block rounded-lg border border-line bg-raised p-4">
            <Markdown source={ticket.body} />
            <CopyButton text={ticket.body} />
          </div>
          {#if ticket.status === "ready" && !trashed}
            <p class="mt-3 text-sm text-muted">
              {ticket.parallel
                ? "Waiting for the agent: it starts right away, in parallel."
                : "Waiting for the agent: it starts once the project is free."}
            </p>
          {/if}
        </section>
      {/if}

      {#if canMessage}
        {@render inputSplitter()}
        <textarea
          data-resizable-input
          style:height="{inputHeight}px"
          class="w-full shrink-0 resize-none rounded-lg border border-line bg-raised p-3 outline-none focus:border-(--project)"
          bind:value={message}
          spellcheck={false}
          placeholder={ticket.status === "needs_input"
            ? "Answer the agent… (Ctrl+Enter to send)"
            : ticket.status === "in_progress"
              ? ticket.agent !== "claude"
                ? "Message the agent; it reads it once its current turn ends… (Ctrl+Enter to send)"
                : 'Message the agent while it works, e.g. "What are you doing right now?" (Ctrl+Enter to send)'
              : "Ask for a change; the agent continues in the same session… (Ctrl+Enter to send)"}
          onkeydown={(e) => e.key === "Enter" && (e.ctrlKey || e.metaKey) && send()}
          onpaste={pasteIntoMessage}></textarea>
        <ImageStrip text={message} />
      {:else if followUp}
        {@render inputSplitter()}
        <textarea
          data-resizable-input
          style:height="{inputHeight}px"
          class="w-full shrink-0 resize-none rounded-lg border border-line bg-raised p-3 outline-none focus:border-(--project)"
          bind:value={feedback}
          spellcheck={false}
          placeholder="Feedback for the agent; it continues in the same session once the ticket is Ready… (Ctrl+S to save, Ctrl+Enter to send to Ready)"
          aria-label="Feedback"
          onkeydown={feedbackShortcut}
          onpaste={(e) => {
            const input = e.currentTarget;
            const { selectionStart, selectionEnd } = input;
            pastedImages(e)?.then((text) => {
              if (text) feedback = feedback.slice(0, selectionStart) + text + feedback.slice(selectionEnd);
            });
          }}></textarea>
        <ImageStrip text={feedback} />
      {/if}
    {/if}

    {#if app.error}
      <p class="text-sm text-danger">{app.error}</p>
    {/if}
  </div>

  {#snippet footer()}
    {#if dialog.mode === "create"}
      {@render modelPicker()}
      {@render parallelToggle()}
      <button class="ml-auto rounded-md px-3 py-1.5 hover:bg-raised" onclick={cancelCreate}>Cancel</button>
      <button
        class="rounded-md border border-line px-3 py-1.5 hover:bg-raised"
        title="Ctrl+S"
        onclick={() => save(false)}
      >
        Create
      </button>
      <button
        class="rounded-md bg-accent px-4 py-1.5 font-medium text-bg"
        title="Ctrl+Enter"
        onclick={() => save(true)}
      >
        Create &amp; send to Ready
      </button>
    {:else if trashed}
      <button class="rounded-md px-3 py-1.5 text-danger hover:bg-raised" onclick={deleteForGood}>
        Delete for good
      </button>
      <button
        class="ml-auto rounded-md bg-accent px-4 py-1.5 font-medium text-bg"
        title="Back to the Planning column"
        onclick={() => ticket && app.restoreTicket(ticket.id)}
      >
        Restore
      </button>
    {:else if followUp}
      <button
        class="rounded-md px-3 py-1.5 text-danger hover:bg-raised"
        title="Moves the ticket to the trash"
        onclick={trash}
      >
        Delete
      </button>
      {@render modelPicker()}
      {@render compactButton()}
      <button
        class="ml-auto rounded-md border border-line px-3 py-1.5 hover:bg-raised disabled:opacity-50"
        disabled={!feedbackDirty}
        title="Ctrl+S"
        onclick={() => saveFeedback(false)}
      >
        Save
      </button>
      <button
        class="rounded-md bg-accent px-4 py-1.5 font-medium text-bg disabled:opacity-50"
        disabled={!feedback.trim()}
        title={feedback.trim() ? "Ctrl+Enter" : "Write feedback for the agent first"}
        onclick={() => saveFeedback(true)}
      >
        Send to Ready
      </button>
    {:else if ticket?.status === "planning"}
      <button
        class="rounded-md px-3 py-1.5 text-danger hover:bg-raised"
        title="Moves the ticket to the trash"
        onclick={trash}
      >
        Delete
      </button>
      {@render modelPicker()}
      {@render parallelToggle()}
      <button
        class="ml-auto rounded-md border border-line px-3 py-1.5 hover:bg-raised disabled:opacity-50"
        disabled={!dirty}
        title="Ctrl+S"
        onclick={() => save(false)}
      >
        Save
      </button>
      <button
        class="rounded-md bg-accent px-4 py-1.5 font-medium text-bg"
        title="Ctrl+Enter"
        onclick={() => save(true)}
      >
        Send to Ready
      </button>
    {:else if ticket?.status === "ready"}
      <button
        class="rounded-md px-3 py-1.5 text-danger hover:bg-raised"
        title="Moves the ticket to the trash"
        onclick={trash}
      >
        Delete
      </button>
      {@render modelPicker()}
      <button
        class="ml-auto rounded-md border border-line px-3 py-1.5 hover:bg-raised"
        onclick={() => move("planning")}
      >
        Back to Planning
      </button>
    {:else if ticket?.status === "done"}
      {@render modelPicker()}
      {@render compactButton()}
      <button
        class="ml-auto rounded-md border border-line px-3 py-1.5 hover:bg-raised"
        title="Keeps the session; write your feedback there and send it to Ready when it's done"
        onclick={backToPlanning}
      >
        Back to Planning
      </button>
      <button
        class="rounded-md border border-line px-3 py-1.5 hover:bg-raised disabled:opacity-50"
        disabled={!message.trim() || sending}
        title="Write a comment for the agent first"
        onclick={() => send()}
      >
        Send back to Ready
      </button>
      <button
        class="rounded-md bg-accent px-4 py-1.5 font-medium text-bg"
        title="Moves the ticket to the trash"
        onclick={trash}
      >
        Close ticket
      </button>
    {:else if ticket?.status === "needs_input"}
      <button class="rounded-md px-3 py-1.5 text-danger hover:bg-raised" onclick={cancel}>Cancel agent</button
      >
      {@render modelPicker()}
      {@render compactButton()}
      <button
        class="ml-auto rounded-md bg-accent px-4 py-1.5 font-medium text-bg disabled:opacity-50"
        disabled={!message.trim() || sending}
        onclick={() => send()}
      >
        Send reply
      </button>
    {:else if ticket?.status === "in_progress"}
      <button class="rounded-md px-3 py-1.5 text-danger hover:bg-raised" onclick={cancel}>Cancel agent</button
      >
      {@render modelPicker()}
      <button
        class="ml-auto rounded-md bg-accent px-4 py-1.5 font-medium text-bg disabled:opacity-50"
        disabled={!message.trim() || sending}
        onclick={() => send()}
      >
        Send message
      </button>
    {/if}
  {/snippet}
</Modal>
