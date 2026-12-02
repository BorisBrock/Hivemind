<script lang="ts">
  import { app } from "$lib/app.svelte";
  import Icon from "./Icon.svelte";

  /** `value` is the model id passed to the agent; null means the agent's default. */
  let {
    agent,
    value,
    onchange,
  }: { agent: string; value: string | null; onchange: (model: string | null) => void } = $props();

  const AGENT_LABELS: Record<string, string> = { claude: "Claude Code", opencode: "OpenCode" };
  const agentLabel = $derived(AGENT_LABELS[agent] ?? agent);
  const models = $derived(app.modelsFor(agent));
  const defaultModel = $derived(agent === "opencode" ? app.settings.opencodeModel : app.settings.claudeModel);
  /** The offered models, plus the picked one if the list doesn't have it (e.g. it failed to load). */
  const options = $derived.by(() => {
    const list = models?.options ?? [];
    return value && !list.some((m) => m.id === value) ? [{ id: value, label: value }, ...list] : list;
  });
  const title = $derived(
    models?.error
      ? `Could not list the models of ${agentLabel}: ${models.error}`
      : `Model ${agentLabel} uses for this ticket. "Default" is the model from the settings.`,
  );
</script>

<label class="flex min-w-0 items-center gap-1.5 text-sm text-muted hover:text-fg" {title}>
  <span class="shrink-0"><Icon name="bot" /></span>
  <select
    class="max-w-56 min-w-0 truncate rounded-md border border-line bg-raised px-2 py-1 text-sm text-fg outline-none focus:border-accent"
    aria-label="Model"
    value={value ?? ""}
    onchange={(e) => onchange(e.currentTarget.value || null)}
  >
    <option value="">Default{defaultModel ? ` (${defaultModel})` : ""}</option>
    {#each options as m (m.id)}
      <option value={m.id}>{m.label}</option>
    {/each}
    {#if !models}
      <option disabled>Loading models…</option>
    {/if}
  </select>
</label>
