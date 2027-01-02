// Example databases of the playground. Their rows are made here from a fixed seed, so every
// visitor gets the same data and the page stays small.

function random(seed) {
  let s = seed >>> 0;
  return () => { s = (s + 0x6d2b79f5) >>> 0; let t = s; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}
const q = (s) => "'" + s.replace(/'/g, "''") + "'";
const num = (n) => (n < 0 ? `-${-n}` : String(n));
function inserts(table, rows, batch = 500) {
  const out = [];
  for (let i = 0; i < rows.length; i += batch) out.push(`INSERT INTO ${table} VALUES\n${rows.slice(i, i + batch).map((r) => `(${r.join(', ')})`).join(',\n')};`);
  return out;
}

const FIRST = ['Aino', 'Eino', 'Helmi', 'Väinö', 'Ella', 'Oliver', 'Sofia', 'Leo', 'Olivia', 'Elias', 'Aada', 'Onni', 'Emma', 'Eetu', 'Lilja', 'Niilo', 'Venla', 'Toivo', 'Lauri'];
const LAST = ['Korhonen', 'Virtanen', 'Mäkinen', 'Nieminen', 'Mäkelä', 'Hämäläinen', 'Laine', 'Heikkinen', 'Koskinen', 'Järvinen', 'Lehtonen', 'Saarinen'];
const CITIES = [['Helsinki', 30], ['Espoo', 14], ['Tampere', 13], ['Vantaa', 11], ['Oulu', 9], ['Turku', 9], ['Jyväskylä', 7], ['Kuopio', 5], ['Lahti', 5], ['Rovaniemi', 3]];
const CATEGORIES = { Books: ['Moomin comic', 'Cookbook', 'Atlas', 'Crime novel', 'Poetry', 'Bird guide'], Games: ['Chess set', 'Puzzle 1000', 'Card game', 'Board game', 'Dice set'], Kitchen: ['Coffee mug', 'Teapot', 'Rye bread pan', 'Knife', 'Cutting board', 'Thermos'], Outdoor: ['Rain jacket', 'Wool socks', 'Headlamp', 'Sauna hat', 'Backpack', 'Rubber boots'], Toys: ['Teddy bear', 'Wooden train', 'Kite', 'Yo-yo', 'Building blocks'] };

function shop() {
  const r = random(2027);
  const pick = (weighted) => { let x = r() * weighted.reduce((s, w) => s + w[1], 0); for (const [v, w] of weighted) { x -= w; if (x < 0) return v; } return weighted[0][0]; };
  const customers = [];
  for (let id = 1; id <= 2000; id++) {
    const f = FIRST[Math.floor(r() * FIRST.length)], l = LAST[Math.floor(r() * LAST.length)];
    const email = `${f}.${l}.${id}@example.fi`.toLowerCase().replace(/ä/g, 'a').replace(/ö/g, 'o');
    customers.push([id, q(`${f} ${l}`), q(pick(CITIES)), q(email), 100000 + id]);
  }
  const products = [];
  let pid = 1;
  for (const [cat, names] of Object.entries(CATEGORIES)) for (const n of names) products.push([pid++, q(n), q(cat), 290 + Math.floor(r() * 46) * 100]);
  const orders = [];
  for (let id = 1; id <= 20000; id++) {
    // some customers buy much more than others, and nobody orders from the last 150
    const c = 1 + Math.floor(Math.pow(r(), 1.6) * 1850);
    const p = 1 + Math.floor(Math.pow(r(), 1.3) * products.length);
    // more orders before Christmas
    let day = 1 + Math.floor(r() * 365);
    if (r() < 0.25) day = 305 + Math.floor(r() * 55);
    orders.push([id, c, p, 1 + Math.floor(r() * r() * 4), day]);
  }
  return [
    'CREATE TABLE customers (id INT PRIMARY KEY, name TEXT NOT NULL, city TEXT, email TEXT UNIQUE, ref INT);',
    'CREATE TABLE products (id INT PRIMARY KEY, name TEXT NOT NULL, category TEXT, price_cents INT CHECK (price_cents >= 0));',
    `CREATE TABLE orders (id INT PRIMARY KEY,
  customer_id INT REFERENCES customers ON DELETE CASCADE,
  product_id INT REFERENCES products,
  qty INT CHECK (qty > 0), day INT CHECK (day BETWEEN 1 AND 366));`,
    ...inserts('customers', customers), ...inserts('products', products), ...inserts('orders', orders),
    `CREATE VIEW sales AS
  SELECT o.id, o.day, (o.day - 1) * 12 / 365 + 1 AS month, c.city, p.category, p.name AS product,
         o.qty, o.qty * p.price_cents AS cents
  FROM orders o JOIN customers c ON c.id = o.customer_id JOIN products p ON p.id = o.product_id;`,
  ];
}

const STATIONS = [['Helsinki', 60, 0], ['Turku', 60, 5], ['Tampere', 61, -8], ['Oulu', 65, -25], ['Sodankylä', 67, -45]];
function weather() {
  const r = random(1);
  const rows = [];
  for (const [city, lat, shift] of STATIONS) {
    let drift = 0;
    for (let day = 1; day <= 365; day++) {
      // tenths of a degree: a year's wave, colder to the north, and weather that lasts a few days
      drift = drift * 0.8 + (r() - 0.5) * 45;
      const season = -Math.cos(((day - 20) / 365) * 2 * Math.PI);
      const t = Math.round(55 + shift - (lat - 60) * 6 + season * (110 + (lat - 60) * 6) + drift);
      rows.push([q(city), day, num(t), Math.round(Math.max(0, r() - 0.55) * 200)]);
    }
  }
  return [
    '-- temp: tenths of a degree Celsius, rain: tenths of a millimetre',
    'CREATE TABLE readings (city TEXT, day INT, temp INT, rain INT);',
    ...inserts('readings', rows),
  ];
}

function company() {
  const people = [
    [1, 'Aino', 'CEO', 'NULL'], [2, 'Eino', 'CTO', 1], [3, 'Helmi', 'CFO', 1], [4, 'Väinö', 'Head of sales', 1],
    [5, 'Ella', 'Engineering lead', 2], [6, 'Oliver', 'Engineering lead', 2], [7, 'Sofia', 'Engineer', 5], [8, 'Leo', 'Engineer', 5],
    [9, 'Olivia', 'Engineer', 5], [10, 'Elias', 'Engineer', 6], [11, 'Aada', 'Engineer', 6], [12, 'Onni', 'Intern', 7],
    [13, 'Emma', 'Accountant', 3], [14, 'Eetu', 'Accountant', 3], [15, 'Lilja', 'Seller', 4], [16, 'Niilo', 'Seller', 4],
    [17, 'Venla', 'Seller', 4], [18, 'Toivo', 'Sales intern', 15],
  ];
  return [
    'CREATE TABLE staff (id INT PRIMARY KEY, name TEXT NOT NULL, title TEXT, boss INT REFERENCES staff ON DELETE SET NULL);',
    ...inserts('staff', people.map(([id, n, t, b]) => [id, q(n), q(t), b])),
  ];
}

export const DATASETS = [
  {
    id: 'shop', title: 'Web shop', make: shop,
    about: '2,000 customers, 28 products and 20,000 orders of one year, and a view <code>sales</code> that joins them. Orders refer to their customer and product by foreign keys.',
    queries: [
      { title: 'Sales by city', sql: `-- The view joins orders to customers and products on their keys.
SELECT city, SUM(cents) / 100 AS euros, COUNT(*) AS orders
FROM sales
GROUP BY city
ORDER BY euros DESC;` },
      { title: 'Month by month, running total', sql: `WITH months AS (
  SELECT month, SUM(cents) / 100 AS euros FROM sales GROUP BY month
)
SELECT month, euros,
       SUM(euros) OVER (ORDER BY month) AS so_far,
       euros - LAG(euros) OVER (ORDER BY month) AS change
FROM months
ORDER BY month;` },
      { title: 'Best customers', sql: `SELECT c.name, c.city, SUM(o.qty * p.price_cents) / 100 AS euros,
       RANK() OVER (ORDER BY SUM(o.qty * p.price_cents) DESC) AS place
FROM orders o
JOIN customers c ON c.id = o.customer_id
JOIN products p ON p.id = o.product_id
GROUP BY c.id, c.name, c.city
ORDER BY place
LIMIT 10;` },
      { title: 'Top product in each category', sql: `WITH totals AS (
  SELECT category, product, SUM(qty) AS sold FROM sales GROUP BY category, product
)
SELECT category, product, sold
FROM (SELECT category, product, sold,
             ROW_NUMBER() OVER (PARTITION BY category ORDER BY sold DESC) AS n
      FROM totals) t
WHERE n = 1
ORDER BY sold DESC;` },
      { title: 'Customers who never ordered', sql: `SELECT c.id, c.name, c.city
FROM customers c LEFT JOIN orders o ON o.customer_id = c.id
WHERE o.id IS NULL
ORDER BY c.id
LIMIT 20;` },
      { title: 'Indexes: key lookup vs scan', sql: `-- customers.id is the PRIMARY KEY and customers.email is UNIQUE, so both have an
-- index: the engine finds the row without reading the table.
SELECT * FROM customers WHERE id = 1234;
SELECT * FROM customers WHERE email = 'eino.saarinen.1234@example.fi';

-- 20,000 correlated lookups through the PRIMARY KEY index.
SELECT COUNT(*) AS tampere_orders FROM orders o
WHERE (SELECT c.city FROM customers c WHERE c.id = o.customer_id) = 'Tampere';

-- The same through customers.ref, which has no index. Every engine notices the
-- repeated lookup and builds a temporary hash of customers for this statement
-- (SQLite would read all customers for every order).
SELECT COUNT(*) AS tampere_orders FROM orders o
WHERE (SELECT c.city FROM customers c WHERE c.ref = o.customer_id + 100000) = 'Tampere';

-- An index of your own: lookups by city now skip the other rows, in queries,
-- UPDATE and DELETE. ROLLBACK takes it away again, so this runs again and again;
-- without BEGIN and ROLLBACK it stays in the session until Reset.
BEGIN;
CREATE INDEX customers_city ON customers (city);
SELECT COUNT(*) AS in_oulu FROM customers WHERE city = 'Oulu';
ROLLBACK;

-- A join on = hashes one side once in every engine, index or not.
SELECT COUNT(*) AS tampere_orders FROM orders o
JOIN customers c ON c.ref = o.customer_id + 100000
WHERE c.city = 'Tampere';` },
      { title: 'A transaction', sql: `-- Changes stay in the session; press Reset to start over.
BEGIN;
UPDATE products SET price_cents = price_cents * 110 / 100 WHERE category = 'Toys';
SELECT name, price_cents FROM products WHERE category = 'Toys';
ROLLBACK;
SELECT name, price_cents FROM products WHERE category = 'Toys';` },
      { title: 'Keys and checks', errors: ['constraint', 'constraint', 'constraint'], sql: `-- orders.customer_id REFERENCES customers, and orders.qty has CHECK (qty > 0).
-- A statement that breaks one fails whole and changes nothing.
INSERT INTO orders VALUES (20001, 99999, 1, 1, 10);   -- no customer 99999
INSERT INTO orders VALUES (20001, 1, 1, 0, 10);       -- qty 0
DELETE FROM products WHERE id = 1;                    -- ordered, no ON DELETE action

-- ON DELETE CASCADE: deleting a customer deletes their orders too.
BEGIN;
SELECT COUNT(*) AS orders_of_1 FROM orders WHERE customer_id = 1;
DELETE FROM customers WHERE id = 1;
SELECT COUNT(*) AS orders_of_1 FROM orders WHERE customer_id = 1;
ROLLBACK;` },
    ],
  },
  {
    id: 'weather', title: 'Weather year', make: weather,
    about: 'A made-up year of daily temperature and rain at five Finnish stations, south to north.',
    queries: [
      { title: 'Frost days per station', sql: `SELECT city, COUNT(*) AS frost_days
FROM readings
WHERE temp < 0
GROUP BY city
ORDER BY frost_days;` },
      { title: 'Monthly mean', sql: `SELECT month, city, AVG(temp) / 10 AS mean_c, MIN(temp) / 10 AS min_c, MAX(temp) / 10 AS max_c
FROM (SELECT city, temp, (day - 1) * 12 / 365 + 1 AS month FROM readings) r
GROUP BY month, city
ORDER BY month, city;` },
      { title: 'Coldest day of each station', sql: `SELECT city, day, temp
FROM (SELECT city, day, temp,
             ROW_NUMBER() OVER (PARTITION BY city ORDER BY temp, day) AS n
      FROM readings) r
WHERE n = 1
ORDER BY temp;` },
      { title: 'Biggest jumps from the day before', sql: `SELECT city, day, temp, temp - prev AS jump
FROM (SELECT city, day, temp, LAG(temp) OVER (PARTITION BY city ORDER BY day) AS prev
      FROM readings) r
WHERE prev IS NOT NULL
ORDER BY ABS(temp - prev) DESC
LIMIT 10;` },
      { title: 'Seven-day mean in Tampere', sql: `SELECT day, temp,
       AVG(temp) OVER (ORDER BY day ROWS BETWEEN 6 PRECEDING AND CURRENT ROW) AS week_mean
FROM readings
WHERE city = 'Tampere' AND day BETWEEN 1 AND 60
ORDER BY day;` },
      { title: 'Rainiest station', sql: `SELECT city, SUM(rain) / 10 AS mm,
       COUNT(CASE WHEN rain > 0 THEN 1 END) AS wet_days
FROM readings GROUP BY city ORDER BY mm DESC;` },
    ],
  },
  {
    id: 'company', title: 'Org chart', make: company,
    about: 'Eighteen people and their bosses: a tree for <code>WITH RECURSIVE</code>, held together by a foreign key to the same table.',
    queries: [
      { title: 'Everyone under the CTO', sql: `WITH RECURSIVE team(id, name, title, depth) AS (
  SELECT id, name, title, 0 FROM staff WHERE title = 'CTO'
  UNION ALL
  SELECT s.id, s.name, s.title, t.depth + 1 FROM staff s JOIN team t ON s.boss = t.id
)
SELECT depth, name, title FROM team ORDER BY depth, name;` },
      { title: 'Chain of command', sql: `WITH RECURSIVE up(id, name, boss, step) AS (
  SELECT id, name, boss, 0 FROM staff WHERE name = 'Onni'
  UNION ALL
  SELECT s.id, s.name, s.boss, u.step + 1 FROM staff s JOIN up u ON s.id = u.boss
)
SELECT step, name FROM up ORDER BY step;` },
      { title: 'Team sizes', sql: `WITH RECURSIVE below(top, id) AS (
  SELECT id, id FROM staff
  UNION ALL
  SELECT b.top, s.id FROM staff s JOIN below b ON s.boss = b.id
)
SELECT s.name, COUNT(*) - 1 AS people_below
FROM below b JOIN staff s ON s.id = b.top
GROUP BY s.name
HAVING COUNT(*) > 1
ORDER BY people_below DESC;` },
      { title: 'Numbers and Fibonacci', sql: `-- LIMIT ends a recursion that would not end by itself.
WITH RECURSIVE fib(n, a, b) AS (
  SELECT 1, 0, 1
  UNION ALL
  SELECT n + 1, b, a + b FROM fib
)
SELECT n, a AS fibonacci FROM fib LIMIT 20;` },
      { title: 'Big numbers', errors: ['overflow', 'overflow'], sql: `-- INT is a 64-bit integer, exact in every build, also in JavaScript.
WITH RECURSIVE fib(n, a, b) AS (
  SELECT 1, 0, 1
  UNION ALL
  SELECT n + 1, b, a + b FROM fib WHERE n < 92
)
SELECT n, a AS fibonacci FROM fib WHERE n > 85;

-- Past 9223372036854775807 there is no right answer, so the statement fails.
SELECT 9223372036854775807 + 1 AS too_big;
SELECT 9223372036854775808 AS too_big;
SELECT -9223372036854775808 AS smallest;` },
      { title: 'Someone leaves', sql: `-- staff.boss REFERENCES staff ON DELETE SET NULL: when a boss leaves,
-- the people under them have no boss until someone is named.
BEGIN;
DELETE FROM staff WHERE name = 'Ella';
SELECT name, title, boss FROM staff WHERE boss IS NULL ORDER BY id;
ROLLBACK;` },
    ],
  },
  {
    id: 'empty', title: 'Empty', make: () => [],
    about: 'An empty database. Write your own tables, or import a CSV file.',
    queries: [
      { title: 'Start here', sql: `CREATE TABLE pets (id INT PRIMARY KEY, name TEXT NOT NULL, kind TEXT, age INT);
INSERT INTO pets VALUES (1, 'Musti', 'dog', 4), (2, 'Mirri', 'cat', 7), (3, 'Pupu', 'rabbit', 2);
SELECT kind, COUNT(*) AS n, AVG(age) AS mean_age FROM pets GROUP BY kind;` },
    ],
  },
];
