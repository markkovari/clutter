Feature: Real-time dashboard
  The dashboard streams live events to all connected WebSocket clients.

  Background:
    Given the control plane is running

  Scenario: Completing a task broadcasts a TaskUpdate WsEvent
    Given a WebSocket client connected to /ws
    And a task exists with status "open"
    When I PATCH the task with pr_url and branch_name
    Then the WebSocket receives a message with type "task_update"
    And the message contains the task id and status "done"
    And the message contains the pr_url

  Scenario: Posting a conversation turn broadcasts it over WebSocket
    Given a WebSocket client connected to /ws
    When I POST /api/conversation with an assistant turn for "agent-7" containing "import error"
    Then the WebSocket receives a message with type "conversation_turn"
    And the message has agent_id "agent-7"
    And the message has role "assistant"
    And the content contains "import error"

  Scenario: WebSocket delivers correctly typed JSON events
    Given a WebSocket client connected to /ws
    When a conversation turn is posted for "agent-status-test"
    Then the WebSocket receives a message with a non-null "type" field
    And the "type" field equals "conversation_turn"

  Scenario: A broadcast event reaches all connected WebSocket clients
    Given two WebSocket clients (ws1, ws2) both connected to /ws
    When a conversation turn is posted for "broadcast-agent"
    Then ws1 receives a "conversation_turn" message with agent_id "broadcast-agent"
    And ws2 receives the same message
