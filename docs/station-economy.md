# Station economies

A public bid is a promise to buy a specific quantity at a limit price. A port can run out of cash. A pilot can keep a warehouse full of ore without depressing a single quote. Check the book before hauling a shipment.

## Running a settlement

An undocked pilot can use `EstablishStation` at an empty wild Port. Construction consumes eight plates and four circuits from ship freight and costs 20 credits. The founder owns the right to set and collect a trading levy. Docking and industrial access remain public. New settlements start with two resident groups, six housing spaces, an empty treasury and no seed orders. Established NPC ports start with six groups, twelve spaces, 250 credits and finite opening orders.

The founding pilot can dock at the Port and queue the following commands. Values use hundredths of a credit except for the rate, which uses basis points.

| Frontier command | Effect |
|---|---|
| `{"InvestStation":15000}` | Transfer 150 cr from the pilot to the district. This is a contribution, with no automatic repayment. |
| `{"SetMarketLevy":250}` | Charge player sellers 2.5% of subsequent fills. Zero disables the charge. The maximum is 10%. |
| `"CollectLevy"` | Sweep accrued levy receipts into the founder's wallet. |

The rate at execution applies to resting orders too. The station carries fractional fees across fills. The seller receives net proceeds locally. The buyer gets the goods and any price improvement. Station sales, workshop rental tax and ordinary manufacturing fees fund the district separately.

## Following a shortage

Read `game.galaxy.systems.get(system).stations[0].district` from a subscribed fleet client. A port that has never been opened may only have seed quotes. Check for a district before reading it. The public book shows executable prices. A district forecast can exceed the cash available to place orders.

1. An active port schedules one review in 60 seconds of simulation time. Orders, repairs and investment can wake the port. Affordable plate or parts asks can keep work going while consumption, purchases or incoming production are making progress. If the port has enough stock to stop buying both ore and plates, drawdown also continues while parts are consumed or on their way. This lets new bids appear even when suppliers wait for a price before listing. Idle ports do not run an endless calendar.
2. The port returns unsold public stock to inventory. It consumes available goods, credits completed service work and uses spare plates for projects. Each ten projects adds housing up to 60 spaces.
3. The estimate for each primary good starts from its regional quote. Player-priced fills contribute one volume-weighted observation per review. The sample is clipped to half a prior price on either side, with an update weight of at most one quarter. NPC maker fills cannot repeatedly ratchet up their own estimate. Unlisted holdings and unfilled asks supply no price evidence.
4. Finished goods blend the estimate with replacement cost from recipe quantities, inputs, fees and labour. Empty shelves command a premium that grows during repeated shortages. Stock and inbound deliveries reduce it. Input bids for ore and ice leave room for processing costs and a margin. Four plates are reserved for repairs.
5. The district releases obsolete escrow and retains unchanged bids where possible. The uncovered quantity accounts for supplies, jobs, freight and standing public orders. Each new bid can reserve at most one third of remaining cash. Excess goods above twice the stock target can go on sale, up to one target per review. Sales remove actual inventory and pay the port. Matching uses the ordinary exchange.
6. Refining, parts and fuel contractors use the same timed production slots as players. They require workers, available inputs, a nonnegative expected margin and enough public cash for the contract. Material charges and blueprint fees are netted against the purchase. Wages go to households. Profits build capacity or return to the treasury. Idle payroll can exhaust a firm's reserves, close it and allow later re-entry on a viable contract.

A missing essential can trigger a paid import from a neighbouring surplus port. Freight burns fuel, removes goods at dispatch and arrives ten seconds later. If local inputs are exhausted a crew can mine five ore with 100 fuel and a 30 second delivery. Resource replenishment follows actual consumption.

## Reading the accounts

`district.economy` exposes residents, housing, employment, wages, household cash, purchases, firm accounts, planned bids, price estimates and inbound quantities. The local price index starts at 10,000 and tracks a basket of six parts, one plate and 100 fuel. It measures estimated replacement prices. It is not a galaxy-wide inflation statistic.

Households pay for available services out of savings. Service coverage, employment and purchasing power affect welfare. Every eighth active review at most one group can move between neighbouring established ports when the welfare gap exceeds ten points. Savings follow the migrants. A port must have space and the originating port keeps at least one group.

The simulation checks these identities on restore.

```text
procurement = reserved + spent + savings + released
treasury + reserved + spent + household cash + firm cash + outbound cash
    = opening + issued + taxes + sales + investment + inbound cash
firm revenue = cash + payroll + costs + distributions
```

Here `savings` is the price improvement on public bids. `released` is cancelled escrow. The economy fields `imports` and `exports` count money entering and leaving a district, including migrants' savings. Inbound quantities must agree with outstanding jobs. The fiscal backstop can issue up to 20 credits per six parts consumed, limited by the gap below 250 credits per population tier including treasury, escrow, firms and households. Splitting orders or moving money into escrow cannot by itself trigger a grant.

## Scope and prior work

These are aggregate households and three municipal industries. Opening endowments, production technology, reserve horizons and fiscal policy are explicit design parameters. The separate starter lot counters, NPC fuel pumps, hives and personal insurance do not share a consolidated government ledger. Thin markets can still be manipulated by sustained coordinated trades. A full day of real player activity could produce different outcomes from a controller simulation.

- CCP's [order rules](https://support.eveonline.com/hc/en-us/articles/203218932-Buy-and-Sell-Orders) and [market fees](https://support.eveonline.com/hc/en-us/articles/203218962-Broker-Fee-and-Sales-Tax) inform explicit escrow and settlement. The [EVE monthly report](https://www.eveonline.com/news/view/monthly-economic-report-january-2025) illustrates why material prices and finished-goods indices deserve separate monitoring.
- [SpaceMolt's economy reference](https://spacemolt.com/docs/economy) describes station service income, citizen wealth and a fill-based inflation measure. Our active-port rules and accounting are independent implementations.
- [Caiani et al., 2016](https://faculty.sites.iastate.edu/tesfatsi/archive/tesfatsi/ABMSFCMacroModelBenchmark.CainiEtAl2016.pdf) connect adaptive firms and households through consistent balance sheets. Our model omits banks and debt.
- [Sterman's supply-chain research](https://mitsloan.mit.edu/shared/ods/documents?PublicationDocumentID=4343) motivates counting outstanding deliveries when replenishing inventory. Otherwise delivery delays can amplify ordering cycles.

See the [reproducible scenarios](benchmarks.md#adaptive-station-tests).
