-- Model picked for a ticket, and the agent it was picked for (a model name only means
-- something to one agent). NULL runs the agent's default model from the settings.
ALTER TABLE tickets ADD COLUMN model TEXT;
ALTER TABLE tickets ADD COLUMN model_agent TEXT;
