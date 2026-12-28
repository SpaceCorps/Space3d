# The shared memory

Made by space3d-dotnet-gen from src/crates/space3d-dotnet-wire. Do not edit.

Layout hash: `61b67740eb911032`

## Numbers

| Name | Value |
| --- | --- |
| MAX_ACTIONS | 32 |
| MAX_EVENTS | 1024 |
| MAX_ROWS | 16384 |
| COMMAND_BYTES | 262144 |
| CALL_BYTES | 65536 |
| ACTIONS_AT | 64 |
| EVENTS_AT | 576 |
| ROWS_AT | 25152 |
| OUT_AT | 1335872 |
| COMMANDS_AT | 1335888 |
| CALL_AT | 1598032 |
| REGION_BYTES | 1663568 |
| HELD | 1 |
| PRESSED | 2 |
| RELEASED | 4 |
| TOUCH_BEGAN | 1 |
| TOUCH_ENDED | 2 |
| ALIVE | 1 |
| BODY | 2 |
| CHANGED_POSITION | 1 |
| CHANGED_ROTATION | 2 |
| CHANGED_SCALE | 4 |
| CHANGED_VELOCITY | 8 |
| CHANGED_SPIN | 16 |
| PART_BUTTON | 0 |
| PART_LEFT | 1 |
| PART_RIGHT | 2 |
| PART_UP | 3 |
| PART_DOWN | 4 |
| PART_DRAG | 5 |
| VALUE_BOOL | 0 |
| VALUE_NUMBER | 1 |
| VALUE_TEXT | 2 |
| VALUE_NUMBERS | 3 |
| CORNER_TOP_LEFT | 0 |
| CORNER_TOP_RIGHT | 1 |
| CORNER_BOTTOM_LEFT | 2 |
| CORNER_BOTTOM_RIGHT | 3 |
| CORNER_CENTRE | 4 |
| APP_RUNS | 0 |
| APP_PAUSED | 1 |
| APP_RESUMED | 2 |
| NET_OFFLINE | 0 |
| NET_CONNECTING | 1 |
| NET_ONLINE | 2 |
| NET_RECONNECTING | 3 |
| NET_SEARCHING | 4 |
| NET_LOBBY | 5 |
| NET_CAME | 1 |
| NET_WENT | 2 |
| NET_CHANGED | 3 |
| NET_MESSAGE | 4 |
| DATA_FAILED | 0 |
| DATA_VALUE | 1 |
| DATA_DONE | 2 |
| DATA_SCORES | 3 |

## Operations

Below 64: commands. From 64 on: direct calls.

| Name | Number | Arguments |
| --- | --- | --- |
| SPAWN | 1 | path text, placed u32, at vec3, count u32, count x (slot u32, generation u32) |
| DESPAWN | 2 | slot u32, generation u32 |
| COLOUR | 3 | slot u32, generation u32, red f32, green f32, blue f32, alpha f32 |
| SOUND | 4 | path text, volume f32, pitch f32 |
| TEXT | 5 | name text, value text, corner u32, size f32, red f32, green f32, blue f32, alpha f32 |
| BIND | 6 | action u32, part u32, key text |
| AMBIENT | 7 | red f32, green f32, blue f32, intensity f32 |
| LOG | 8 | level u32, line text |
| NET_CONNECT | 9 | url text, name text |
| NET_LEAVE | 10 |  |
| NET_SEND | 11 | message u32, length u32, bytes |
| NET_BIND | 12 | id u32, at vec3, count u32, count x (slot u32, generation u32) |
| NET_SIGN_IN | 13 | url text, name text, profile text, folder text, mode text |
| NET_SIGN_OUT | 14 |  |
| NET_LOAD | 15 | url text, name text, profile text, folder text, id u32, key text |
| NET_SAVE | 16 | url text, name text, profile text, folder text, id u32, key text, value text |
| NET_NAME | 17 | url text, name text, profile text, folder text |
| NET_LEADERBOARD | 18 | url text, name text, profile text, folder text, id u32, board text, top u32 |
| NET_MY_SCORE | 19 | url text, name text, profile text, folder text, id u32, board text |
| NET_MATCH | 20 | url text, name text, profile text, folder text, mode text |
| NET_HOST | 21 | url text, name text, profile text, folder text, mode text, most u32 |
| NET_JOIN | 22 | url text, name text, profile text, folder text, code text |
| NET_READY | 23 | ready u32 |
| NET_START_LOBBY | 24 |  |
| SCREEN_BUTTON | 25 | action u32, corner u32, label text |
| QUIT | 26 |  |
| NET_DELETE_ACCOUNT | 27 | url text, name text, profile text, folder text, id u32 |
| DESCRIBE | 64 | path text, from u32 -> length u32, then the bytes that fit of: count u32, count x (name text, body u32, position vec3, rotation quat, scale vec3, components u32, components x (name text, fields u32, fields x (name text, value))) |
| RAYS | 65 | count u32, count x (origin vec3, direction vec3, longest f32, ignored slot + 1 u32) -> count x (hit slot + 1 u32, generation u32, distance f32, point vec3, normal vec3) |
| FLUSH | 66 | -> nothing |
| NET_POLL | 67 | -> status u32, more u32, player lo u32, player hi u32, reason text, then records (NET_CAME, NET_WENT, NET_CHANGED, NET_MESSAGE) |
| NET_STATE | 68 | id u32, state u32 -> there u32, then the bytes |
| NET_ACCOUNT | 69 | -> owns u32, status u32, reason text, name text, waited f32, lobby u32 |
| NET_DATA | 70 | -> there u32, id u32, outcome u32, then text, or for DATA_SCORES: count u32, count x (rank lo u32, rank hi u32, score lo u32, score hi u32, me u32, name text) |
| NET_LOBBY_STATE | 71 | -> there u32, then code text, hosting u32, most u32, me lo u32, me hi u32, count u32, count x (player lo u32, player hi u32, ready u32, host u32, name text) |

## Header (52 bytes)

| Offset | Field | Type |
| --- | --- | --- |
| 0 | hash_low | U32 |
| 4 | hash_high | U32 |
| 8 | tick | U32 |
| 12 | frame | U32 |
| 16 | step | F32 |
| 20 | rows_used | U32 |
| 24 | events_used | U32 |
| 28 | events_waiting | U32 |
| 32 | mouse_x | F32 |
| 36 | mouse_y | F32 |
| 40 | width | F32 |
| 44 | height | F32 |
| 48 | app_state | U32 |

## Action (16 bytes)

| Offset | Field | Type |
| --- | --- | --- |
| 0 | x | F32 |
| 4 | y | F32 |
| 8 | bits | U32 |
| 12 | spare | U32 |

## Event (24 bytes)

| Offset | Field | Type |
| --- | --- | --- |
| 0 | kind | U32 |
| 4 | a_slot | U32 |
| 8 | a_generation | U32 |
| 12 | b_slot | U32 |
| 16 | b_generation | U32 |
| 20 | spare | U32 |

## Row (80 bytes)

| Offset | Field | Type |
| --- | --- | --- |
| 0 | position | Vec3 |
| 12 | flags | U32 |
| 16 | rotation | Quat |
| 32 | scale | Vec3 |
| 44 | changed | U32 |
| 48 | velocity | Vec3 |
| 60 | generation | U32 |
| 64 | spin | Vec3 |
| 76 | spare | U32 |

## Out (16 bytes)

| Offset | Field | Type |
| --- | --- | --- |
| 0 | commands_used | U32 |
| 4 | rows_changed | U32 |
| 8 | rows_used | U32 |
| 12 | spare | U32 |
