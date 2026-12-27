# What grouping inventory requests changes

**If the 200 keys are already known, ask for the complete selection once.** If a client can show the first rows early, try a first request for 16 parts followed by one for the remaining 184. The two-reply plan prepared the first viewport nearly as early as repeated groups of 16, with only 236 extra bytes on the client link compared with a single reply.

These measurements use a synthetic read-only selection and a persistent Python → Rust → Node pipeline on one Windows x64 laptop. Each pair is **primary / repeat**. Times are in microseconds. The last column is the 95th percentile for the complete read.

| General on 200 rows | Requests | Bytes on client link | First chunk checked | First 16 rendered | Complete | p95 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| One at a time | 200 | 66,284 | 168 / 185 | 2,100 / 2,383 | 24,366 / 27,286 | 30,927 / 35,120 |
| Up to 16 | 13 | 22,152 | 195 / 222 | 218 / 242 | 2,181 / 2,473 | 3,090 / 3,237 |
| 16 then 184 | 2 | 19,556 | 203 / 214 | 225 / 236 | 765 / 815 | 1,130 / 1,188 |
| All 200 | 1 | 19,320 | 559 / 583 | 577 / 602 | 589 / 616 | 866 / 937 |

The first chunk contains a different number of parts in each plan. Compare the **first 16 rendered** column to hold visible content constant. Rendering here means preparing a string. It excludes browser layout and paint.

## How much came from grouping?

Each writer below is compared with its own 200 individual requests. Each cell measures the change in time to finish the whole selection.

| Writer | Groups of up to 16 | 16 then 184 | All 200 |
| --- | ---: | ---: | ---: |
| Native General | 10.92× / 11.08× | 31.50× / 32.78× | 41.64× / 43.05× |
| Standard JSON | 8.37× / 8.45× | 17.34× / 18.86× | 20.35× / 21.12× |
| orjson | 9.50× / 9.68× | 24.09× / 24.83× | 29.10× / 29.37× |
| msgspec | 8.97× / 9.30× | 22.71× / 23.54× | 26.52× / 28.38× |

Grouping reached 10× in **nine of 16 comparisons** in both studies and in every individual process for those nine. The four comparisons outside this table asked for only 16 parts. Combining those into one General response gave 9.55× / 9.82×. A single part has no grouping opportunity.

## How much came from the format?

**No equally grouped comparison with standard JSON reached 10×.** For a single 200-part response, General took 589 / 616 µs compared with 808 / 905 µs for orjson, with 19,320 and 46,301 bytes respectively on the client link. The same General reader lost to orjson on a single part at 0.97× / 0.93×.

| General relative to the same request pattern | vs standard JSON | vs orjson | vs msgspec |
| --- | ---: | ---: | ---: |
| 16 then 184 | 2.31× / 2.16× | 1.31× / 1.34× | 1.43× / 1.42× |
| All 200 | 2.50× / 2.53× | 1.38× / 1.46× | 1.59× / 1.56× |

## What the test does

A requester knows an authorized selection before it starts. The [producer](../pilot/producer.py) slices a prepared list of 200 fictional inventory records. A [Rust relay](../examples/inventory.rs) forwards each bounded reply to the [Node consumer](../pilot/ranges.mjs). The consumer verifies each range against an independent expected stream ID, count and revision before joining it to the preceding ranges. The range IDs are unique to a start and length in this fixed fixture. A real system must also bind the selection to the caller, ordering, permissions and lifetime. Reject the whole read if any reply is stale or incomplete.

The transport has one outstanding request. It uses the same persistent processes and local pipes as the [full and incremental pilot](pilot.md). All four writers use the same prepared rows. Their receivers check the corresponding schema, values and message identity. The initial study compared equal batches with a short last reply where needed. Its results suggested trying a first request for the visible rows followed by one request for everything else. We reran the complete comparison with that option. The tables and linked data use only these two new studies.

- Each study uses ten independent process sets. Each runs four shuffled warmup rounds followed by 51 measured rounds. Each round includes one way to read a single part, two ways to read 16 and four ways to read 200, for each of four writers.
- Each study measures 14,280 complete reads containing 477,360 request and response pairs. Each read must match all reference records and both rendered views. These equality checks run outside the timer. Message validation runs inside it.
- The first chunk time includes receiving, checking and collecting every row of the first response. The viewport time ends when the first 16 rows or fewer have been rendered into an HTML string. Completion includes assembling the full selection and rendering the final 16 rows for larger selections. The consumer withholds the result until the entire selection passes. A real UI would need a separate policy to display provisional rows.
- Payload bytes include each snapshot envelope. `wire_bytes` counts the Node-facing link, adding an eight-byte request and a 28-byte response header per call, including timing fields. The other pipe between Rust and Python also carries the payload and has 28 bytes of framing per call. No transport header is part of the serializer format.
- Durations are medians across process medians. The p95 column uses the median across each process's nearest-rank p95. Gains are medians of paired process ratios before rounding. `vs_serial` holds the writer fixed. `vs_json`, `vs_orjson` and `vs_msgspec` hold the chunk schedule fixed. No measurement subtracts dispatch time.
- This experiment excludes database access, process startup, interactive delays, DOM updates and network conditions. It does not model concurrent requests, unpredictable keys or live ERP traffic. A shorter time to collect the first chunk does not establish time to first paint.

## Repeat the study

Use the [pilot setup](pilot.md#measure-the-application-path) and an otherwise idle machine. Build the package set once and keep it fixed for both runs.

```sh
python tools/pilot.py --native --packages target/clients --fast-json --batch-output target/batch-a
python tools/pilot.py --native --packages target/clients --fast-json --batch-output target/batch-b
python tools/pilot.py --compare target/batch-a target/batch-b
```

[Primary summary](measurements/batch-primary/summary.csv) · [Primary setup](measurements/batch-primary/study.json) · [Primary samples](measurements/batch-primary/samples.csv.gz)

[Repeat summary](measurements/batch-repeat/summary.csv) · [Repeat setup](measurements/batch-repeat/study.json) · [Repeat samples](measurements/batch-repeat/samples.csv.gz)
