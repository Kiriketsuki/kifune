# Probe correction

The first scoring pass ran the frozen probe on the first three builds. Its report comparison included the generated timestamp, and its online-mode fixture inherited access to the Windows credential store. The probe made real read-only Boat plan requests. It did not mutate Boat resources. No service output or credentials are included in the scorecard or judge material.

Discard those preliminary probe results. The corrected probe supplies a synthetic credential, points the API at a loopback fixture server, strips inherited proxy variables and ignores the report's generated timestamp. The plan check requires a live plan response from the fixture. The task, conditions, seven probe criteria, three judge criteria and prune rule remain as registered. Every build receives the same corrected probe. Record this instrumentation change with the results.
