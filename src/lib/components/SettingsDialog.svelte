<script lang="ts">
  import { getVersion } from "@tauri-apps/api/app";
  import { open } from "@tauri-apps/plugin-dialog";
  import { app, errorMessage } from "$lib/app.svelte";
  import { commands, PALETTE_SIZE } from "$lib/bindings";
  import { PALETTES, THEMES } from "$lib/theme";
  import Modal from "./Modal.svelte";

  const AGENTS = [
    {
      id: "claude",
      label: "Claude Code",
      exe: "claude",
      pathKey: "claudePath",
      modelKey: "claudeModel",
      modelHint: "Claude Code's default (e.g. sonnet, opus, haiku)",
    },
    {
      id: "opencode",
      label: "OpenCode",
      exe: "opencode",
      pathKey: "opencodePath",
      modelKey: "opencodeModel",
      modelHint: "OpenCode's default (provider/model, e.g. opencode/big-pickle)",
    },
    {
      id: "vibe",
      label: "Mistral Vibe",
      exe: "vibe",
      pathKey: "vibePath",
      modelKey: "vibeModel",
      modelHint: "Vibe's default (model alias, e.g. mistral-medium-3.5)",
    },
  ] as const;
  type Agent = (typeof AGENTS)[number];

  const agent = $derived(AGENTS.find((a) => a.id === app.settings.agent) ?? AGENTS[0]);

  // Drafts of the text fields, saved when a field loses focus; everything else applies immediately.
  let drafts = $state({
    claudePath: app.settings.claudePath,
    claudeModel: app.settings.claudeModel,
    opencodePath: app.settings.opencodePath,
    opencodeModel: app.settings.opencodeModel,
    vibePath: app.settings.vibePath,
    vibeModel: app.settings.vibeModel,
  });
  let check = $state<{ ok: boolean; text: string } | null>(null);
  let checking = $state(false);

  const close = () => (app.settingsOpen = false);

  // Stamped into Cargo.toml from the git tag by tools/set-version.sh; 0.0.0 in untagged builds.
  let version = $state<string | null>(null);
  getVersion().then(
    (v) => (version = v),
    () => {},
  );

  async function saveText() {
    const changed = (Object.keys(drafts) as (keyof typeof drafts)[]).some(
      (k) => drafts[k].trim() !== app.settings[k],
    );
    if (!changed) return;
    check = null;
    const trimmed = Object.fromEntries(Object.entries(drafts).map(([k, v]) => [k, v.trim()]));
    await app.updateSettings(trimmed);
  }

  async function selectAgent(a: Agent) {
    check = null;
    await app.updateSettings({ agent: a.id });
  }

  async function browse() {
    const picked = await open({
      title: `Choose the ${agent.exe} executable`,
      defaultPath: drafts[agent.pathKey] || undefined,
    });
    if (typeof picked === "string") {
      drafts[agent.pathKey] = picked;
      await saveText();
    }
  }

  async function runCheck() {
    checking = true;
    try {
      check = { ok: true, text: await commands.checkAgent(agent.id, drafts[agent.pathKey]) };
    } catch (e) {
      check = { ok: false, text: errorMessage(e) };
    }
    checking = false;
  }
</script>

<Modal title="Settings" onclose={close}>
  <div class="space-y-6">
    <section>
      <h3 class="mb-2 text-xs font-semibold tracking-wider text-muted uppercase">Theme</h3>
      {#each [{ dark: true, label: "Dark" }, { dark: false, label: "Light" }] as group (group.label)}
        <div class="mb-1 text-[11px] text-muted">{group.label}</div>
        <div class="mb-3 grid grid-cols-4 gap-2">
          {#each THEMES.filter((t) => t.dark === group.dark) as theme (theme.id)}
            {@const selected = app.settings.theme === theme.id}
            <!-- Each card sets data-theme on itself, so it previews that theme's colours. -->
            <button
              data-theme={theme.id}
              class={[
                "rounded-lg border-2 bg-(--wz-bg) p-1.5 text-left text-(--wz-fg) transition",
                selected ? "border-accent" : "border-transparent hover:border-line",
              ]}
              aria-pressed={selected}
              title={theme.label}
              onclick={() => app.updateSettings({ theme: theme.id })}
            >
              <div class="mb-1.5 flex h-9 gap-1">
                <span class="w-1/4 rounded-sm bg-(--wz-surface)"></span>
                <span class="flex flex-1 flex-col gap-0.5 rounded-sm bg-(--wz-surface) p-0.5">
                  <span class="h-2 rounded-sm border-l-2 border-(--p-0) bg-(--wz-raised)"></span>
                  <span class="h-2 rounded-sm border-l-2 border-(--p-1) bg-(--wz-raised)"></span>
                  <span class="mt-auto h-1.5 w-1/2 rounded-sm bg-(--wz-accent)"></span>
                </span>
              </div>
              <span class="block truncate text-xs font-medium">{theme.label}</span>
            </button>
          {/each}
        </div>
      {/each}
    </section>

    <section>
      <h3 class="mb-2 text-xs font-semibold tracking-wider text-muted uppercase">Ticket colours</h3>
      <div class="space-y-2">
        {#each PALETTES as palette (palette.id)}
          <button
            data-palette={palette.id}
            class="flex w-full items-center gap-3 rounded-lg border-2 bg-raised px-3 py-2"
            class:border-accent={app.settings.palette === palette.id}
            class:border-transparent={app.settings.palette !== palette.id}
            aria-pressed={app.settings.palette === palette.id}
            onclick={() => app.updateSettings({ palette: palette.id })}
          >
            <span class="w-36 shrink-0 text-left text-sm font-medium">{palette.label}</span>
            <span class="flex gap-1">
              {#each Array(PALETTE_SIZE) as _, i (i)}
                <span class="size-4 rounded-full" style:background="var(--p-{i})"></span>
              {/each}
            </span>
          </button>
        {/each}
      </div>
    </section>

    <section>
      <h3 class="mb-2 text-xs font-semibold tracking-wider text-muted uppercase">Projects panel</h3>
      <div class="flex items-center gap-3 text-sm">
        <span class="text-muted">Projects without a group:</span>
        {#each [{ id: "top", label: "Above groups" }, { id: "bottom", label: "Below groups" }] as option (option.id)}
          <label
            class="flex items-center gap-2 rounded-lg border-2 bg-raised px-3 py-1.5"
            class:border-accent={app.settings.ungroupedProjects === option.id}
            class:border-transparent={app.settings.ungroupedProjects !== option.id}
          >
            <input
              type="radio"
              name="ungrouped-projects"
              value={option.id}
              checked={app.settings.ungroupedProjects === option.id}
              onchange={() => app.updateSettings({ ungroupedProjects: option.id })}
            />
            {option.label}
          </label>
        {/each}
      </div>
    </section>

    <section>
      <h3 class="mb-2 text-xs font-semibold tracking-wider text-muted uppercase">Transcript</h3>
      <label class="flex items-center gap-2 text-sm">
        <input
          type="checkbox"
          class="accent-accent"
          checked={app.settings.transcriptTimestamps !== false}
          onchange={(e) => app.updateSettings({ transcriptTimestamps: e.currentTarget.checked })}
        />
        Show timestamps and gaps between entries
      </label>
    </section>

    <section class="space-y-3">
      <h3 class="text-xs font-semibold tracking-wider text-muted uppercase">Coding agent</h3>
      <div class="flex gap-2">
        {#each AGENTS as a (a.id)}
          <label
            class="flex flex-1 items-center gap-2 rounded-lg border-2 bg-raised px-3 py-2 text-sm"
            class:border-accent={agent.id === a.id}
            class:border-transparent={agent.id !== a.id}
          >
            <input
              type="radio"
              name="agent"
              value={a.id}
              checked={agent.id === a.id}
              onchange={() => selectAgent(a)}
            />
            {a.label}
          </label>
        {/each}
      </div>
      <p class="text-xs text-muted">
        Used for new agent sessions. Tickets that already have a session keep their agent.
      </p>

      <label class="block">
        <span class="mb-1 block text-xs font-medium text-muted">{agent.label} executable</span>
        <div class="flex gap-2">
          <input
            class="min-w-0 flex-1 rounded-md border border-line bg-raised px-3 py-2 font-mono text-sm outline-none focus:border-accent"
            bind:value={drafts[agent.pathKey]}
            onblur={saveText}
            placeholder="Found on PATH"
          />
          <button type="button" class="rounded-md border border-line px-3 hover:bg-raised" onclick={browse}>
            Browse…
          </button>
          <button
            type="button"
            class="rounded-md border border-line px-3 hover:bg-raised disabled:opacity-50"
            disabled={checking}
            onclick={runCheck}
          >
            {checking ? "Checking…" : "Check"}
          </button>
        </div>
        {#if check}
          <p class="mt-1 text-xs break-all" class:text-danger={!check.ok} class:text-muted={check.ok}>
            {check.ok ? "✓ " : ""}{check.text}
          </p>
        {/if}
      </label>

      <label class="block">
        <span class="mb-1 block text-xs font-medium text-muted"
          >Default model (tickets can pick their own)</span
        >
        <input
          class="w-full rounded-md border border-line bg-raised px-3 py-2 font-mono text-sm outline-none focus:border-accent"
          bind:value={drafts[agent.modelKey]}
          onblur={saveText}
          placeholder={agent.modelHint}
        />
      </label>

      <p class="rounded-lg border border-danger/40 bg-danger/10 p-3 text-xs leading-relaxed">
        <strong>Agents run fully autonomously.</strong> They can read, change and delete files and run any command
        your user account may run, also outside the project folder. Use version control so you can review and undo
        their changes.
      </p>
    </section>
  </div>

  {#snippet footer()}
    {#if version}
      <span class="text-xs text-muted select-text" title="Hivemind version">
        Hivemind {version === "0.0.0" ? "development build" : `v${version}`}
      </span>
    {/if}
    <button class="ml-auto rounded-md bg-accent px-4 py-1.5 font-medium text-bg" onclick={close}>Done</button>
  {/snippet}
</Modal>
