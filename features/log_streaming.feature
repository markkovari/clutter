Feature: Real-time log streaming via NATS
  Agent log lines flow through NATS to the dashboard WebSocket,
  decoupled from the container runtime (works for Docker and K8s).

  Background:
    Given the control plane is running with NATS

  Scenario: Agent publishes logs to NATS
    Given an agent running a task with NATS_URL set
    When the agent logs a message
    Then a JSON message is published to agent.{agent_id}.logs
    And the payload contains agent_id, task_id, and an array of log lines

  Scenario: Control plane relays logs to WebSocket
    Given a WebSocket client connected to /ws
    And a NATS subscriber for agent.*.logs
    When a log message arrives on agent.agent-1.logs
    Then a system_log event is broadcast to the WebSocket client
    And the event contains the same agent_id, task_id, and lines

  Scenario: Logs are buffered and flushed in batches
    Given an agent logging many lines rapidly
    When 5 log lines are buffered
    Then the buffer is flushed as a single NATS message
    And the lines array contains all 5 entries

  Scenario: Remaining logs flush on agent exit
    Given an agent with 3 buffered log lines
    When the agent script exits
    Then the remaining 3 lines are flushed to NATS before shutdown
