# ai6-api

The AI6 provider kinds a provider implements without linking the Station: the Source,
Tracker, safe-house, account provider and agent terminal kinds (the account provider is coqui-acp's, with a host lent to each call), as Guatiao `#[guatiao::kind]` traits, and the value types their
slots carry. `ai6` re-exports every item at its old path. The API header is `AGENTS.md`.
