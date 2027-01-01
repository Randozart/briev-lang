# Run register

One row per gate or benchmark run, appended automatically by
`scripts/run_record.py` (wired into `scripts/gate.py` and
`benchmarks/build_and_bench.sh`). **Never edit a row**: a timestamped record is
historical, and the numbers belong to the commit and tree named beside them.

Columns, in order: `when` (ISO-8601 local time at the END of the run), `commit`
(short hash, with a `-dirty` suffix when the worktree had uncommitted tracked
changes -- a dirty run says nothing about the commit alone), `what`
(`gate:<mode>`, `bench:<suite>`, or a caller-supplied label), `outcome`, `detail`
(counts and numbers, one line), `evidence` (the manifest or results path the row
summarises).

This is the only table in the file: anything added here must stay parseable by
`tests/run_record.rs`, so keep prose as prose.

| when | commit | what | outcome | detail | evidence |
|---|---|---|---|---|---|
| 2026-12-12T14:09:27+01:00 | 8341131da | gate:quick | fail | 4213/4456 tests, runner=nextest | target/gate-results/20261212T130403Z-6166e73f7c51/manifest.json |
| 2026-12-12T15:03:11+01:00 | fd88ec3bd-dirty | gate:quick | fail | 4374/4456 tests, runner=nextest | target/gate-results/20261212T133015Z-57efb9bc183a/manifest.json |
| 2026-12-12T15:59:32+01:00 | 82ff60f39 | gate:quick | pass | 4457/4457 tests, runner=nextest | target/gate-results/20261212T141831Z-b025258c02be/manifest.json |
| 2026-12-12T18:42:15+01:00 | 191bcc23d | gate:quick | fail | 4378/4460 tests, runner=nextest | target/gate-results/20261212T171130Z-6d7811476933/manifest.json |
| 2026-12-12T22:01:06+01:00 | 28a20a467-dirty | gate:quick | fail | 4217/4462 tests, runner=nextest | target/gate-results/20261212T205848Z-b7314dc199ff/manifest.json |
| 2026-12-12T23:26:42+01:00 | 8d41f4ba0-dirty | gate:quick | fail | 4218/4463 tests, runner=nextest | target/gate-results/20261212T222516Z-2765ebb4ea75/manifest.json |
| 2026-12-13T09:13:05+01:00 | f31b210d0-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-13T09:13:12+01:00 | f31b210d0-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-13T09:14:15+01:00 | f31b210d0-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-13T09:15:06+01:00 | f31b210d0-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-13T09:15:56+01:00 | f31b210d0-dirty | bench:build_and_bench | fail | rows=1 failures=1 | benchmarks/results/ |
| 2026-12-13T09:17:39+01:00 | f31b210d0-dirty | bench:build_and_bench | fail | rows=1 failures=1 | benchmarks/results/ |
| 2026-12-13T09:31:45+01:00 | f72ce9704 | bench:build_and_bench | fail | rows=44 failures=1 | benchmarks/results/ |
| 2026-12-13T10:19:51+01:00 | d2ef8cc58-dirty | gate:quick | interrupted | 4219/4465 tests, runner=nextest | target/gate-results/20261213T090512Z-5d50c8c5abed/manifest.json |
| 2026-12-13T10:34:59+01:00 | d2ef8cc58-dirty | gate:quick | interrupted | 4219/4465 tests, runner=nextest | target/gate-results/20261213T091959Z-c672d1143661/manifest.json |
| 2026-12-13T11:26:53+01:00 | 9fa9a73f6-dirty | gate:quick | fail | 4381/4470 tests, runner=nextest | target/gate-results/20261213T101322Z-842dcee49f36/manifest.json |
| 2026-12-13T11:42:09+01:00 | 9fa9a73f6-dirty | gate:quick | fail | 4388/4470 tests, runner=nextest | target/gate-results/20261213T101322Z-ab2ede254ee0/manifest.json |
| 2026-12-13T12:17:05+01:00 | 75ebb96d6-dirty | gate:quick | interrupted | 4221/4470 tests, runner=nextest | target/gate-results/20261213T105727Z-c375db6ac75f/manifest.json |
| 2026-12-13T14:09:24+01:00 | b447109bf-dirty | gate:quick | fail | 4220/4476 tests, runner=nextest | target/gate-results/20261213T130401Z-aa8408717a7a/manifest.json |
| 2026-12-13T14:48:08+01:00 | c8cfe6176-dirty | gate:quick | interrupted | 4223/4476 tests, runner=nextest | target/gate-results/20261213T132843Z-f33f445d4430/manifest.json |
| 2026-12-13T15:43:33+01:00 | b901da4e8 | bench:build_and_bench | fail | rows=44 failures=1 | benchmarks/results/ |
| 2026-12-13T15:55:18+01:00 | b901da4e8-dirty | bench:build_and_bench | fail | rows=44 failures=1 | benchmarks/results/ |
| 2026-12-13T16:31:38+01:00 | 80d3432b1-dirty | gate:quick | fail | 4392/4476 tests, runner=nextest | target/gate-results/20261213T150840Z-0441a63d8f85/manifest.json |
| 2026-12-13T16:44:33+01:00 | 80d3432b1-dirty | gate:quick | fail | 4392/4476 tests, runner=nextest | target/gate-results/20261213T151635Z-eb91409bff75/manifest.json |
| 2026-12-13T16:45:04+01:00 | 80d3432b1-dirty | gate:quick | fail | 4391/4476 tests, runner=nextest | target/gate-results/20261213T153428Z-8df3d0f3ffea/manifest.json |
| 2026-12-13T17:05:30+01:00 | 65166507c-dirty | gate:quick | pass | 4476/4476 tests, runner=nextest | target/gate-results/20261213T154855Z-04b23f08a262/manifest.json |
| 2026-12-13T17:08:10+01:00 | 65166507c-dirty | gate:quick | pass | 4476/4476 tests, runner=nextest | target/gate-results/20261213T155150Z-9532e845eb6c/manifest.json |
| 2026-12-13T18:27:51+01:00 | ca6f88092-dirty | gate:quick | fail | 4398/4480 tests, runner=nextest | target/gate-results/20261213T170811Z-b4b01aded13e/manifest.json |
| 2026-12-13T18:27:54+01:00 | ca6f88092-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T170815Z-50130daf78a6/manifest.json |
| 2026-12-13T18:50:54+01:00 | d0f2fc15f-dirty | gate:quick | fail | 4398/4480 tests, runner=nextest | target/gate-results/20261213T173107Z-dc8986058fba/manifest.json |
| 2026-12-13T18:51:00+01:00 | d0f2fc15f-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T173111Z-fde12f6b5538/manifest.json |
| 2026-12-13T19:13:34+01:00 | f51e34b3f-dirty | gate:quick | fail | 4396/4480 tests, runner=nextest | target/gate-results/20261213T175359Z-ffd825b85e31/manifest.json |
| 2026-12-13T19:13:39+01:00 | f51e34b3f-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T175403Z-518f5eb1b5a8/manifest.json |
| 2026-12-13T19:47:10+01:00 | b7140ae4b-dirty | gate:quick | fail | 4397/4480 tests, runner=nextest | target/gate-results/20261213T182503Z-dcc23586e9df/manifest.json |
| 2026-12-13T19:47:16+01:00 | b7140ae4b-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T182507Z-bceacdb0da0e/manifest.json |
| 2026-12-13T20:29:23+01:00 | 223796865-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T190757Z-4dacfac92157/manifest.json |
| 2026-12-13T20:29:24+01:00 | 223796865-dirty | gate:quick | fail | 4398/4480 tests, runner=nextest | target/gate-results/20261213T190755Z-6e978aa76b8e/manifest.json |
| 2026-12-13T20:42:31+01:00 | eae22d689-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T193042Z-a7c0ddcff0df/manifest.json |
| 2026-12-13T21:39:05+01:00 | 6093150bd-dirty | gate:quick | fail | 4398/4480 tests, runner=nextest | target/gate-results/20261213T202543Z-f5a17e33d6c9/manifest.json |
| 2026-12-13T22:12:31+01:00 | c790c2d16-dirty | gate:quick | pass | 4480/4480 tests, runner=nextest | target/gate-results/20261213T205930Z-4c3f90bf54d6/manifest.json |
| 2026-12-15T10:56:46+02:00 | 816b43ace-dirty | gate:quick | fail | 4204/4491 tests, runner=nextest | target/gate-results/20261215T085253Z-58edc94e2359/manifest.json |
| 2026-12-15T11:05:53+02:00 | 816b43ace-dirty | gate:quick | pass | 4491/4491 tests, runner=nextest | target/gate-results/20261215T085639Z-3915e02111f5/manifest.json |
| 2026-12-16T12:36:39+01:00 | 061d5a1b4-dirty | gate:quick | fail | 4453/4535 tests, runner=nextest | target/gate-results/20261216T112310Z-72a2057ded5c/manifest.json |
| 2026-12-16T12:57:32+01:00 | 061d5a1b4-dirty | gate:quick | fail | 4453/4535 tests, runner=nextest | target/gate-results/20261216T114004Z-e90f4ecd2518/manifest.json |
| 2026-12-16T13:05:32+01:00 | 061d5a1b4-dirty | bench:build_and_bench | pass | rows=44 failures=0 | benchmarks/results/ |
| 2026-12-17T16:55:32+01:00 | fb6c5fd3c-dirty | gate:quick | pass | 4562/4562 tests, runner=nextest | target/gate-results/20261217T154651Z-2b7e257232b0/manifest.json |
| 2026-12-18T12:41:33+01:00 | 6918fefd4 | gate:quick | pass | 4592/4592 tests, runner=nextest | target/gate-results/20261218T113240Z-d54f6b3356b5/manifest.json |
| 2026-12-18T14:34:22+01:00 | ac9c94fb5 | gate:quick | pass | 4593/4593 tests, runner=nextest | target/gate-results/20261218T132425Z-bd632184839e/manifest.json |
| 2026-12-19T16:22:37+01:00 | a38659b53-dirty | gate:quick | fail | 4596/4681 tests, runner=nextest | target/gate-results/20261219T151258Z-d42be0cd2940/manifest.json |
| 2026-12-19T16:49:12+01:00 | a38659b53-dirty | gate:quick | pass | 4681/4681 tests, runner=nextest | target/gate-results/20261219T153758Z-a91ab9c65df7/manifest.json |
| 2026-12-19T17:41:33+01:00 | 22467ab08 | gate:quick | pass | 4689/4689 tests, runner=nextest | target/gate-results/20261219T163322Z-1432fe4ad53f/manifest.json |
| 2026-12-19T22:13:07+01:00 | 08e9211b6-dirty | gate:quick | fail | 4412/4704 tests, runner=nextest | target/gate-results/20261219T210544Z-56e166a015be/manifest.json |
| 2026-12-19T22:21:27+01:00 | 08e9211b6-dirty | gate:quick | fail | 4412/4704 tests, runner=nextest | target/gate-results/20261219T211911Z-f863f54087ff/manifest.json |
| 2026-12-19T22:21:29+01:00 | 08e9211b6-dirty | gate:quick | fail | 4412/4704 tests, runner=nextest | target/gate-results/20261219T211911Z-8a6a4b3803ec/manifest.json |
| 2026-12-19T22:30:24+01:00 | 08e9211b6-dirty | gate:quick | fail | 4621/4704 tests, runner=nextest | target/gate-results/20261219T212222Z-742da9e12453/manifest.json |
| 2026-12-19T22:41:19+01:00 | 08e9211b6-dirty | gate:quick | pass | 4704/4704 tests, runner=nextest | target/gate-results/20261219T213235Z-6de2232fea20/manifest.json |
| 2026-12-19T23:30:45+01:00 | 08e9211b6-dirty | gate:quick | fail | 4622/4704 tests, runner=nextest | target/gate-results/20261219T222247Z-aa435f25e397/manifest.json |
| 2026-12-19T23:39:05+01:00 | 08e9211b6-dirty | gate:quick | pass | 4704/4704 tests, runner=nextest | target/gate-results/20261219T223122Z-3e509027ea6d/manifest.json |
| 2026-12-20T09:02:13+01:00 | 69b3f842d-dirty | gate:quick | fail | 4424/4725 tests, runner=nextest | target/gate-results/20261220T080031Z-211711350408/manifest.json |
| 2026-12-20T09:11:51+01:00 | 69b3f842d-dirty | gate:quick | fail | 4425/4726 tests, runner=nextest | target/gate-results/20261220T080614Z-ec0052d6120d/manifest.json |
| 2026-12-20T09:28:02+01:00 | 69b3f842d-dirty | gate:quick | fail | 4634/4726 tests, runner=nextest | target/gate-results/20261220T081520Z-8b001bc43029/manifest.json |
| 2026-12-20T09:44:36+01:00 | 69b3f842d-dirty | gate:quick | pass | 4726/4726 tests, runner=nextest | target/gate-results/20261220T083535Z-ad4bd4ce4091/manifest.json |
| 2026-12-20T10:25:53+01:00 | 69b3f842d-dirty | gate:quick | pass | 4726/4726 tests, runner=nextest | target/gate-results/20261220T091530Z-67478a934d17/manifest.json |
| 2026-12-20T11:59:35+01:00 | 542462b97-dirty | gate:quick | pass | 4726/4726 tests, runner=nextest | target/gate-results/20261220T104958Z-2b63d6cf5ee4/manifest.json |
| 2026-12-20T12:30:43+01:00 | f04009548-dirty | gate:quick | interrupted | 4428/4727 tests, runner=nextest | target/gate-results/20261220T112034Z-d60598bda7ab/manifest.json |
| 2026-12-20T12:39:03+01:00 | f04009548-dirty | gate:quick | pass | 4727/4727 tests, runner=nextest | target/gate-results/20261220T112643Z-5f8040ed028b/manifest.json |
| 2026-12-20T13:08:48+01:00 | 3f5246b45-dirty | gate:quick | pass | 4728/4728 tests, runner=nextest | target/gate-results/20261220T115752Z-74a30de865c7/manifest.json |
| 2026-12-21T11:00:02+01:00 | dea042ed6-dirty | gate:quick | pass | 4748/4748 tests, runner=nextest | target/gate-results/20261221T095052Z-621a210ea3a3/manifest.json |
| 2026-12-21T11:45:20+01:00 | 3a857de3e-dirty | gate:quick | pass | 4750/4750 tests, runner=nextest | target/gate-results/20261221T103124Z-f8d156ec50c6/manifest.json |
| 2026-12-21T12:26:03+01:00 | 9a8c2e171-dirty | gate:quick | fail | 4665/4754 tests, runner=nextest | target/gate-results/20261221T111643Z-37165062a6cd/manifest.json |
| 2026-12-21T12:34:15+01:00 | 9a8c2e171-dirty | gate:quick | pass | 4754/4754 tests, runner=nextest | target/gate-results/20261221T112437Z-ac81e253d8af/manifest.json |
| 2026-12-21T13:39:34+01:00 | 925ce6512-dirty | gate:quick | pass | 4762/4762 tests, runner=nextest | target/gate-results/20261221T123038Z-19ce342b38b6/manifest.json |
| 2026-12-21T14:08:21+01:00 | d0d8d4cce-dirty | gate:quick | pass | 4774/4774 tests, runner=nextest | target/gate-results/20261221T125851Z-5603285de881/manifest.json |
| 2026-12-21T14:48:10+01:00 | bf7c699d6-dirty | gate:quick | pass | 4786/4786 tests, runner=nextest | target/gate-results/20261221T133708Z-e2c0aae9167e/manifest.json |
| 2026-12-21T15:51:58+01:00 | d6333372d-dirty | gate:quick | pass | 4794/4794 tests, runner=nextest | target/gate-results/20261221T143958Z-8005159c4825/manifest.json |
| 2026-12-21T16:34:58+01:00 | 595267cbd-dirty | gate:quick | pass | 4794/4794 tests, runner=nextest | target/gate-results/20261221T152110Z-7fdb1cd889a0/manifest.json |
| 2026-12-21T16:59:32+01:00 | 76f03102f-dirty | gate:quick | pass | 4812/4812 tests, runner=nextest | target/gate-results/20261221T155132Z-a372f39ecf76/manifest.json |
| 2026-12-21T18:00:52+01:00 | 7fe25e60d-dirty | gate:quick | pass | 4820/4820 tests, runner=nextest | target/gate-results/20261221T165232Z-dacb5ccc17e9/manifest.json |
| 2026-12-21T19:36:54+01:00 | 3918f516b-dirty | gate:quick | fail | 4728/4823 tests, runner=nextest | target/gate-results/20261221T182700Z-d27f4f670b14/manifest.json |
| 2026-12-21T19:45:16+01:00 | 3918f516b-dirty | gate:quick | pass | 4823/4823 tests, runner=nextest | target/gate-results/20261221T183734Z-0f4b6b7c389f/manifest.json |
| 2026-12-21T20:39:18+01:00 | 1be2536a0-dirty | gate:quick | pass | 4827/4827 tests, runner=nextest | target/gate-results/20261221T192928Z-11935c0811a0/manifest.json |
| 2026-12-21T21:47:50+01:00 | b913d4f37-dirty | gate:quick | pass | 4830/4830 tests, runner=nextest | target/gate-results/20261221T203813Z-e23982f75881/manifest.json |
| 2026-12-21T23:52:28+01:00 | d3cef7126-dirty | gate:quick | pass | 4831/4831 tests, runner=nextest | target/gate-results/20261221T224428Z-f39ea802b810/manifest.json |
| 2026-12-22T08:27:21+01:00 | 9d79ba8fb-dirty | gate:quick | fail | 4518/4833 tests, runner=nextest | target/gate-results/20261222T072458Z-d598df013d22/manifest.json |
| 2026-12-22T08:28:01+01:00 | 9d79ba8fb-dirty | gate:quick | infrastructure_error | 0/0 tests, runner=nextest | target/gate-results/20261222T072801Z-355ba15cd15d/manifest.json |
| 2026-12-22T08:35:51+01:00 | 9d79ba8fb-dirty | gate:quick | fail | 4734/4833 tests, runner=nextest | target/gate-results/20261222T072818Z-d6ae79a8ae2d/manifest.json |
| 2026-12-22T08:44:09+01:00 | 9d79ba8fb-dirty | gate:quick | pass | 4833/4833 tests, runner=nextest | target/gate-results/20261222T073635Z-3f1bad037bc6/manifest.json |
| 2026-12-22T10:24:14+01:00 | 93d8ee7a5-dirty | gate:quick | pass | 4833/4833 tests, runner=nextest | target/gate-results/20261222T091114Z-28015a6deb07/manifest.json |
| 2026-12-22T11:13:00+01:00 | 7c315a8a0-dirty | gate:quick | pass | 4836/4836 tests, runner=nextest | target/gate-results/20261222T095922Z-73a85dbb2c40/manifest.json |
| 2026-12-23T08:51:35+01:00 | 28d6556d0-dirty | gate:quick | fail | 4554/4874 tests, runner=nextest | target/gate-results/20261223T074827Z-6b515eecc6b8/manifest.json |
| 2026-12-23T09:08:34+01:00 | 28d6556d0-dirty | gate:quick | fail | 4778/4874 tests, runner=nextest | target/gate-results/20261223T080028Z-a19139ff76cf/manifest.json |
| 2026-12-23T09:36:47+01:00 | 28d6556d0-dirty | gate:quick | pass | 4876/4876 tests, runner=nextest | target/gate-results/20261223T082806Z-5c37cdf48c57/manifest.json |
| 2026-12-23T09:54:06+01:00 | 28d6556d0-dirty | gate:quick | pass | 4877/4877 tests, runner=nextest | target/gate-results/20261223T084708Z-0613758929f1/manifest.json |
| 2026-12-23T10:30:12+01:00 | 28d6556d0-dirty | gate:quick | pass | 4877/4877 tests, runner=nextest | target/gate-results/20261223T092254Z-f1ee772daed6/manifest.json |
| 2026-12-23T11:04:27+01:00 | 28d6556d0-dirty | gate:quick | pass | 4877/4877 tests, runner=nextest | target/gate-results/20261223T095552Z-4ff8968236d9/manifest.json |
| 2026-12-23T12:00:40+01:00 | 28d6556d0-dirty | gate:quick | pass | 4878/4878 tests, runner=nextest | target/gate-results/20261223T105129Z-1a06984055b4/manifest.json |
| 2026-12-23T15:53:50+01:00 | b26477ff7-dirty | gate:quick | pass | 4886/4886 tests, runner=nextest | target/gate-results/20261223T144654Z-dd6dcc81445a/manifest.json |
| 2026-12-23T17:24:03+01:00 | 7b2afa123-dirty | gate:quick | fail | 4796/4891 tests, runner=nextest | target/gate-results/20261223T161132Z-d79c66130391/manifest.json |
| 2026-12-23T17:26:22+01:00 | 7b2afa123-dirty | gate:quick | infrastructure_error | 0/0 tests, runner=nextest | target/gate-results/20261223T162543Z-ba4e08a188ae/manifest.json |
| 2026-12-23T17:47:56+01:00 | ef430cc1d-dirty | gate:quick | fail | 4797/4892 tests, runner=nextest | target/gate-results/20261223T163553Z-203aa73e2b24/manifest.json |
| 2026-12-23T17:56:07+01:00 | ef430cc1d-dirty | gate:quick | fail | 4797/4892 tests, runner=nextest | target/gate-results/20261223T164613Z-c10b95f94e53/manifest.json |
| 2026-12-23T18:06:33+01:00 | df30dfe88-dirty | gate:quick | pass | 4892/4892 tests, runner=nextest | target/gate-results/20261223T165807Z-e996f69d5a3d/manifest.json |
| 2026-12-23T18:46:52+01:00 | c47b5225b-dirty | gate:quick | pass | 4893/4893 tests, runner=nextest | target/gate-results/20261223T173827Z-30566a9bc50a/manifest.json |
| 2026-12-23T21:49:25+01:00 | 66e988357 | bench:build_and_bench | fail | rows=44 failures=1 | benchmarks/results/ |
| 2026-12-23T21:51:28+01:00 | 66e988357-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-23T22:23:06+01:00 | a30a38a2e-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-23T22:23:07+01:00 | a30a38a2e-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-23T22:23:08+01:00 | a30a38a2e-dirty | bench:build_and_bench | pass | rows=1 failures=0 | benchmarks/results/ |
| 2026-12-23T22:33:00+01:00 | a9a8fcdd9-dirty | gate:quick | fail | 0/4893 tests, runner=nextest | target/gate-results/20261223T213145Z-0374db3de40b/manifest.json |
| 2026-12-23T23:17:51+01:00 | 29aa326ec-dirty | gate:quick | fail | 4573/4901 tests, runner=nextest | target/gate-results/20261223T221450Z-87adea4df0b5/manifest.json |
| 2026-12-23T23:44:08+01:00 | 9ca632aa9-dirty | gate:quick | fail | 4806/4901 tests, runner=nextest | target/gate-results/20261223T224013Z-62f90522c9f3/manifest.json |
| 2026-12-23T23:48:57+01:00 | 9ca632aa9-dirty | gate:quick | fail | 4806/4901 tests, runner=nextest | target/gate-results/20261223T224512Z-256a645020b0/manifest.json |
| 2026-12-23T23:54:33+01:00 | 9ca632aa9-dirty | gate:quick | pass | 4901/4901 tests, runner=nextest | target/gate-results/20261223T225048Z-26c9847db1b4/manifest.json |
| 2026-12-24T00:03:30+01:00 | 631c18bad-dirty | gate:quick | fail | 4806/4901 tests, runner=nextest | target/gate-results/20261223T225918Z-05c5a7239d77/manifest.json |
| 2026-12-24T00:08:05+01:00 | cc122a447-dirty | gate:quick | pass | 4901/4901 tests, runner=nextest | target/gate-results/20261223T230421Z-3eca933b8829/manifest.json |
| 2026-12-24T08:14:06+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:14:14+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:15+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:16+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:18+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:27+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:27+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:15:27+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:19:31+01:00 | 9ef08370b-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:24:27+01:00 | 9ef08370b-dirty | gate:quick | pass | 4902/4902 tests, runner=nextest | target/gate-results/20261224T071941Z-45c12e6e3050/manifest.json |
| 2026-12-24T08:34:27+01:00 | 387100063-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:34:35+01:00 | 387100063-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T08:40:20+01:00 | 387100063-dirty | gate:quick | pass | 4902/4902 tests, runner=nextest | target/gate-results/20261224T073608Z-4cb93332577c/manifest.json |
| 2026-12-24T09:10:14+01:00 | 7f9e21fed | bench:build_and_bench | fail | rows=44 failures=1 unavailable=1 | benchmarks/results/ |
| 2026-12-24T09:11:29+01:00 | 7f9e21fed-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T09:20:56+01:00 | 7f9e21fed-dirty | bench:build_and_bench | pass | rows=44 failures=0 unavailable=1 | benchmarks/results/ |
| 2026-12-24T11:16:13+01:00 | b940d482f-dirty | gate:quick | pass | 4917/4917 tests, runner=nextest | target/gate-results/20261224T101214Z-40588936b778/manifest.json |
| 2026-12-24T12:41:30+01:00 | 34d11132b-dirty | gate:quick | fail | 4832/4927 tests, runner=nextest | target/gate-results/20261224T113447Z-99faf23be77f/manifest.json |
| 2026-12-24T13:00:35+01:00 | 34d11132b-dirty | gate:quick | pass | 4928/4928 tests, runner=nextest | target/gate-results/20261224T115454Z-c92bcf9e03ca/manifest.json |
| 2026-12-24T13:49:32+01:00 | 34d11132b-dirty | gate:quick | pass | 4921/4921 tests, runner=nextest | target/gate-results/20261224T124453Z-47eba3a6be65/manifest.json |
| 2026-12-24T14:38:32+01:00 | ea8b2a9f1-dirty | gate:quick | pass | 4938/4938 tests, runner=nextest | target/gate-results/20261224T133309Z-155f080e1357/manifest.json |
| 2026-12-24T14:39:15+01:00 | ea8b2a9f1-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T14:49:06+01:00 | ea8b2a9f1-dirty | bench:build_and_bench | pass | rows=44 failures=0 unavailable=1 | benchmarks/results/ |
| 2026-12-24T15:08:24+01:00 | ea8b2a9f1-dirty | gate:quick | pass | 4939/4939 tests, runner=nextest | target/gate-results/20261224T140321Z-73e5d0547a43/manifest.json |
| 2026-12-24T15:09:30+01:00 | ea8b2a9f1-dirty | bench:build_and_bench | pass | rows=1 failures=0 unavailable=0 | benchmarks/results/ |
| 2026-12-24T15:24:56+01:00 | 34d11132b-dirty | gate:quick | pass | 4921/4921 tests, runner=nextest | target/gate-results/20261224T142007Z-00c36ccb8e5b/manifest.json |
| 2026-12-24T16:38:31+01:00 | 5716a55a1 | gate:quick | fail | 4864/4960 tests, runner=nextest | target/gate-results/20261224T153407Z-f115c0c5dc3a/manifest.json |
| 2026-12-24T16:54:13+01:00 | 5716a55a1-dirty | gate:quick | pass | 4962/4962 tests, runner=nextest | target/gate-results/20261224T154910Z-d6b1c380bbcc/manifest.json |
| 2026-12-24T17:38:40+01:00 | 5716a55a1-dirty | gate:quick | pass | 4962/4962 tests, runner=nextest | target/gate-results/20261224T163416Z-f748c4973941/manifest.json |
| 2026-12-24T18:05:05+01:00 | 5716a55a1-dirty | gate:quick | pass | 4962/4962 tests, runner=nextest | target/gate-results/20261224T170021Z-4998a30f4a19/manifest.json |
| 2026-12-24T19:35:10+01:00 | 0a0eef1d6-dirty | gate:quick | pass | 4975/4975 tests, runner=nextest | target/gate-results/20261224T182834Z-7d918b10e222/manifest.json |
| 2026-12-24T20:04:32+01:00 | 1bc0f9dd6-dirty | gate:quick | fail | 4885/4980 tests, runner=nextest | target/gate-results/20261224T185945Z-fa3dea42461a/manifest.json |
| 2026-12-24T20:20:20+01:00 | 1bc0f9dd6-dirty | gate:quick | pass | 4980/4980 tests, runner=nextest | target/gate-results/20261224T191528Z-68dd03dacd67/manifest.json |
| 2026-12-24T20:26:15+01:00 | 1bc0f9dd6-dirty | gate:quick | pass | 4975/4975 tests, runner=nextest | target/gate-results/20261224T192130Z-5a89b553005e/manifest.json |
| 2026-12-24T20:37:31+01:00 | 1bc0f9dd6-dirty | gate:quick | pass | 4980/4980 tests, runner=nextest | target/gate-results/20261224T193149Z-f5e0f1cdc221/manifest.json |
| 2026-12-24T20:42:56+01:00 | 1bc0f9dd6-dirty | gate:quick | pass | 4975/4975 tests, runner=nextest | target/gate-results/20261224T193819Z-f0bd5864e578/manifest.json |
| 2026-12-24T20:47:03+01:00 | 1bc0f9dd6-dirty | gate:quick | pass | 4980/4980 tests, runner=nextest | target/gate-results/20261224T194146Z-6ebd1af56d48/manifest.json |
| 2026-12-24T21:20:14+01:00 | 4dccd4711 | gate:quick | pass | 4997/4997 tests, runner=nextest | target/gate-results/20261224T201544Z-45a2c217f1f0/manifest.json |
| 2026-12-24T21:52:01+01:00 | 4166b0976 | gate:quick | pass | 4997/4997 tests, runner=nextest | target/gate-results/20261224T204735Z-9a607448ef40/manifest.json |
| 2026-12-25T13:11:48+01:00 | b482560eb-dirty | gate:quick | pass | 5011/5011 tests, runner=nextest | target/gate-results/20261225T120612Z-c02ec6571578/manifest.json |
| 2026-12-25T21:24:37+01:00 | b482560eb-dirty | gate:quick | pass | 5011/5011 tests, runner=nextest | target/gate-results/20261225T202005Z-05f33211d3f1/manifest.json |
| 2026-12-27T16:14:11+01:00 | 7f89fea4c-dirty | gate:quick | fail | 4947/5043 tests, runner=nextest | target/gate-results/20261227T150724Z-f9f76968cca0/manifest.json |
| 2026-12-27T16:21:39+01:00 | 7f89fea4c-dirty | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T151750Z-acbb77025266/manifest.json |
| 2026-12-27T16:46:26+01:00 | 38745b053-dirty | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T153808Z-9dd1d71360d4/manifest.json |
| 2026-12-27T17:38:17+01:00 | 96bb5c23c-dirty | gate:quick | fail | 4947/5043 tests, runner=nextest | target/gate-results/20261227T163252Z-5ab7e17e73bb/manifest.json |
| 2026-12-27T17:43:22+01:00 | 96bb5c23c-dirty | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T163917Z-9327a5fd2423/manifest.json |
| 2026-12-27T17:51:46+01:00 | 71020af98 | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T164804Z-d58f467e8d65/manifest.json |
| 2026-12-27T18:04:24+01:00 | 71020af98-dirty | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T165756Z-c63e5dad3761/manifest.json |
| 2026-12-27T18:08:47+01:00 | 6498e6909 | gate:quick | pass | 5043/5043 tests, runner=nextest | target/gate-results/20261227T170445Z-873daf818d71/manifest.json |
| 2026-12-27T18:53:23+01:00 | c95abe3ec-dirty | gate:quick | pass | 5046/5046 tests, runner=nextest | target/gate-results/20261227T174728Z-fbfbe1b0907b/manifest.json |
| 2026-12-27T18:58:50+01:00 | 91dd875c3 | gate:quick | pass | 5046/5046 tests, runner=nextest | target/gate-results/20261227T175454Z-15e37618f542/manifest.json |
| 2026-12-27T19:18:10+01:00 | c15750408-dirty | gate:quick | pass | 5046/5046 tests, runner=nextest | target/gate-results/20261227T181052Z-c113bab55f3a/manifest.json |
| 2026-12-27T19:26:37+01:00 | fb77908b5 | gate:quick | pass | 5046/5046 tests, runner=nextest | target/gate-results/20261227T182042Z-936eaee0a674/manifest.json |
| 2026-12-27T20:10:15+01:00 | 55ac7fc63-dirty | gate:quick | pass | 5047/5047 tests, runner=nextest | target/gate-results/20261227T190551Z-168474e42fa4/manifest.json |
| 2026-12-27T20:15:57+01:00 | 61a08b067 | gate:quick | pass | 5047/5047 tests, runner=nextest | target/gate-results/20261227T191137Z-2ebe7ba1a3c4/manifest.json |
| 2026-12-28T11:02:27+01:00 | e7a5f4546-dirty | gate:quick | pass | 5067/5067 tests, runner=nextest | target/gate-results/20261228T095620Z-37105857f011/manifest.json |
| 2026-12-30T10:25:28+01:00 | 22f5ae4c0-dirty | gate:quick | pass | 5123/5123 tests, runner=nextest | target/gate-results/20261230T092121Z-1f5e8c95e952/manifest.json |
| 2026-12-30T12:54:56+01:00 | 2ae1f7bd2-dirty | gate:quick | pass | 5123/5123 tests, runner=nextest | target/gate-results/20261230T115012Z-23369bc060f2/manifest.json |
| 2026-12-30T13:21:08+01:00 | 9e0080ce7-dirty | gate:quick | pass | 5123/5123 tests, runner=nextest | target/gate-results/20261230T121642Z-b7f6ffaa5b7c/manifest.json |
| 2026-12-30T14:23:37+01:00 | 80468023d-dirty | gate:quick | pass | 5123/5123 tests, runner=nextest | target/gate-results/20261230T131816Z-01269f142442/manifest.json |
| 2026-12-30T16:02:44+01:00 | 4eba74c06-dirty | gate:quick | pass | 5124/5124 tests, runner=nextest | target/gate-results/20261230T145839Z-f761fe61ea34/manifest.json |
| 2026-12-30T16:33:17+01:00 | dfb933158-dirty | gate:quick | pass | 5124/5124 tests, runner=nextest | target/gate-results/20261230T152912Z-6287ae27dc1d/manifest.json |
| 2026-12-30T17:08:20+01:00 | b1d102c9e-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T160350Z-bc0e32a20c7d/manifest.json |
| 2026-12-30T17:54:53+01:00 | a8e4f44d3-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T165052Z-4b76ead39f4d/manifest.json |
| 2026-12-30T18:23:03+01:00 | 581c056a4-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T171844Z-0ef5becebb74/manifest.json |
| 2026-12-30T18:39:33+01:00 | e34094ed6-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T173531Z-35638ba3b05d/manifest.json |
| 2026-12-30T19:11:22+01:00 | 992115e31-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T180719Z-d77ffad5e98f/manifest.json |
| 2026-12-30T19:36:09+01:00 | 5639791a5-dirty | gate:quick | pass | 5126/5126 tests, runner=nextest | target/gate-results/20261230T183156Z-b2d334ea46a0/manifest.json |
| 2026-12-30T21:17:43+01:00 | 549211030-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261230T201329Z-6201882d4807/manifest.json |
| 2026-12-30T22:48:49+01:00 | 9adfcf548-dirty | gate:quick | fail | 4792/5133 tests, runner=nextest | target/gate-results/20261230T214645Z-26645d80af3e/manifest.json |
| 2026-12-30T23:02:49+01:00 | 9adfcf548-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261230T215807Z-6333d01c6fd7/manifest.json |
| 2026-12-30T23:24:48+01:00 | 4b286c9d8-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261230T222003Z-73fe980628a4/manifest.json |
| 2026-12-30T23:45:55+01:00 | 1109cb71a-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261230T224147Z-29550f76b81d/manifest.json |
| 2026-12-31T00:28:29+01:00 | 05df1b502-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261230T232303Z-5d5b3e95ca51/manifest.json |
| 2026-12-31T07:34:45+01:00 | 4f8f05b92-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T063004Z-3922354b3af2/manifest.json |
| 2026-12-31T10:18:40+02:00 | 767124455-dirty | gate:quick | fail | 4777/5143 tests, runner=nextest | target/gate-results/20261231T081500Z-c6aa116be6f9/manifest.json |
| 2026-12-31T10:28:26+02:00 | 767124455-dirty | gate:quick | pass | 5143/5143 tests, runner=nextest | target/gate-results/20261231T081903Z-b5f1c24a71ec/manifest.json |
| 2026-12-31T09:37:16+01:00 | 69fcc3cc5-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T083315Z-c7f39144bb70/manifest.json |
| 2026-12-31T10:16:02+01:00 | 82ed8b6c7-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T091055Z-33d33a781134/manifest.json |
| 2026-12-31T12:21:37+01:00 | 3429880e4-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T111640Z-9ae56e920da3/manifest.json |
| 2026-12-31T12:57:21+01:00 | 2f1f031cb-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T115208Z-6ee302027b0f/manifest.json |
| 2026-12-31T14:29:45+01:00 | 91693d9af-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T132537Z-ea53db7508f9/manifest.json |
| 2026-12-31T15:04:06+01:00 | 69f8f3cc9-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T135937Z-714f2758f52b/manifest.json |
| 2026-12-31T15:22:05+01:00 | f06004719-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T141808Z-f26af2a4655d/manifest.json |
| 2026-12-31T18:38:49+01:00 | 413d70516-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T173444Z-ceb59501db15/manifest.json |
| 2026-12-31T19:12:45+01:00 | e61650c20-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T180812Z-89f59813e94e/manifest.json |
| 2026-12-31T19:58:19+01:00 | 6224316de-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T185342Z-129214224eb3/manifest.json |
| 2026-12-31T20:17:57+01:00 | fb571966f-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T191219Z-a88c257becaf/manifest.json |
| 2026-12-31T20:33:34+01:00 | ab12f8a36-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T192929Z-601b99865c47/manifest.json |
| 2026-12-31T21:32:10+01:00 | e005296e1-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T202738Z-a1955d31bbca/manifest.json |
| 2026-12-31T21:50:50+01:00 | 428aaff32-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T204634Z-3e5896b264aa/manifest.json |
| 2026-12-31T23:11:07+01:00 | cfbee99a9-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T220700Z-2228f6a19ad5/manifest.json |
| 2026-12-31T23:32:23+01:00 | 6a304065c-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T222813Z-b565bba08380/manifest.json |
| 2027-01-01T00:08:51+01:00 | 9d7e0ebd7-dirty | gate:quick | pass | 5133/5133 tests, runner=nextest | target/gate-results/20261231T230432Z-a63ecb16f335/manifest.json |
| 2027-01-01T01:37:17+01:00 | bfc391315-dirty | gate:quick | pass | 5186/5186 tests, runner=nextest | target/gate-results/20270101T002901Z-cf6681f0a7ef/manifest.json |
| 2027-01-01T02:06:20+01:00 | 5aa9cff14-dirty | gate:quick | pass | 5188/5188 tests, runner=nextest | target/gate-results/20270101T005815Z-6ff3ec3b3dd0/manifest.json |
