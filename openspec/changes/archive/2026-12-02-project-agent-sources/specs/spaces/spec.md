## MODIFIED Requirements

### Requirement: Sources a Space allows
A Space's sources SHALL list the MCP servers and local CLIs its loops, the Assistant and its projects' coordinators and implementers may use, in the format job recipes use (see `scheduled-jobs`), each with its read tools or command prefixes and, optionally, its act tools or command prefixes, some of which the human may mark "Do without asking". Tools and prefixes saved before act lists existed SHALL read as read tools. The Space's page SHALL edit them. Job runs in the Space SHALL use only read tools and prefixes, as their recipe allows; act lists and marks SHALL never reach a loop. The Assistant SHALL use every Space's sources as assistant says ("The Assistant uses apps through Space sources", "Reading is free; acting needs a card"). For an MCP server reached by URL, the Assistant's first turn that meets a tool Wiffletree has not seen SHALL stop before the model acts and start again with that tool denied, and its act tools SHALL run through the one-tool Claude run assistant describes ("The Assistant uses apps through Space sources"). A source MAY name a claude.ai connector, such as `claude.ai Google Calendar`, by the name `claude mcp list` shows; the Assistant on Claude SHALL use it as assistant describes, and on Codex it SHALL be unavailable. A loop whose recipe lists a connector SHALL run only on Claude, and SHALL be offered that connector's read tools alone, with every other tool of it and every server its recipe does not list denied, and with none of the human's own Claude settings loaded; a start that offers a server or tool not yet denied SHALL stop before the model acts and start again with it denied. A loop SHALL never be offered a connector's act tools. Issue threads SHALL use no source. A project's coordinator and implementers on Claude SHALL use the read tools of the MCP sources of their own project's Space alone, and on Codex no source, as workspace-host says ("Project agents load only their Space's MCP sources"); its act lists and marks, its CLI sources and its claude.ai connectors SHALL never reach them. Only the human's client SHALL change a Space's sources, act lists or marks.

#### Scenario: Linear in Sage
- **WHEN** the user adds the Linear MCP server with its list and read tools to Sage's sources
- **THEN** `space.yaml` lists the server and those tools, no other Space's sources change, and the Assistant's next turn is offered those Linear tools and no others

#### Scenario: Gmail with an act tool
- **WHEN** the user adds a Gmail MCP server to Personal with `search_threads` and `read_thread` as read tools and `send_message` as an act tool
- **THEN** the Assistant can read mail at once, its provider is not offered `send_message`, and a send reaches Gmail only through an action card

#### Scenario: Gmail reached by URL
- **WHEN** the same Gmail source is an HTTP MCP server that also offers `delete_thread`, not seen before
- **THEN** the Assistant's first turn stops before the model acts and starts again with `delete_thread` denied, it reads mail with `search_threads` and `read_thread`, and an `act` for `send_message` raises a card whose Run sends through a Claude run offered only `send_message`, held to the card's exact arguments

#### Scenario: Google Calendar as a claude.ai connector
- **WHEN** the user adds `claude.ai Google Calendar` to Personal with `list_events` read and `create_event` act
- **THEN** the Assistant on Claude reads events with `list_events` and is offered no other Calendar tool and no connector Personal does not list, and Run on a `create_event` card goes through a Claude run offered only that tool

#### Scenario: A morning brief through claude.ai connectors
- **WHEN** Personal's Morning brief loop lists `claude.ai Gmail` with `search_threads` and `claude.ai Google Calendar` with `list_events`
- **THEN** its run starts on Claude, reads mail and events with those tools only, is offered no other tool of either connector and no other server of the human's, and on a Codex-only Job row does not start, saying Codex cannot reach a claude.ai connector

#### Scenario: A loop on the same source
- **WHEN** a Personal loop lists the Gmail source
- **THEN** its runs are offered `search_threads` and `read_thread` only

#### Scenario: Mixpanel for a project's agents
- **WHEN** Sage lists a Mixpanel MCP server with `get_events` as a read tool and `create_dashboard` as an act tool, and a project in Sage and one in Personal each have a coordinator and an implementer on Claude
- **THEN** the Sage project's two agents can call `get_events` and never `create_dashboard`, and the Personal project's agents are offered no Mixpanel tool
