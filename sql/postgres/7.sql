-- magic_automations, schema version 7: what a page of runs reads, found
-- by its runs rather than by everything the rule keeps.
--
-- `jobs_run`: a rule's jobs by run (`Engine::run_jobs`, and the jobs not
-- ended of `Engine::run_summaries`). `log_run_ends`: each run's start and
-- end. `log_run_actions`: each run's job outcomes by job, the latest of
-- each found without reading what the run decided of its rows.

CREATE INDEX jobs_run ON magic_automations.jobs (rule_id, run, id);

CREATE INDEX log_run_ends ON magic_automations.log (run, id)
    WHERE entry->>'kind' IN ('triggered', 'finished');

CREATE INDEX log_run_actions ON magic_automations.log (run, (entry->>'job'), id)
    WHERE entry->>'kind' = 'action';
