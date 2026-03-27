Feature: Agent heartbeat
  Agents send periodic heartbeats to keep their tasks from being requeued
  by the timeout watchdog.

  Background:
    Given the control plane is running

  Scenario: Heartbeat refreshes task timestamp
    Given a task in "in_progress" status claimed by "agent-1"
    When the agent sends a heartbeat for the task
    Then the task's updated_at is refreshed
    And the task remains in_progress

  Scenario: HTTP heartbeat endpoint returns 204
    Given a task exists in the queue
    When I POST /api/tasks/:id/heartbeat
    Then the response is 204 No Content

  Scenario: Heartbeat has no effect on open tasks
    Given a task in "open" status
    When I POST /api/tasks/:id/heartbeat
    Then the response is 204 No Content
    And the task remains open (updated_at unchanged)

  Scenario: Watchdog requeues tasks without heartbeats
    Given a task in "in_progress" status for longer than the timeout
    And the agent has not sent a heartbeat
    When the watchdog runs
    Then the task is requeued to "open" status
