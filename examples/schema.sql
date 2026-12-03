-- A small shop, the schema the examples and the tests introspect. The role
-- `automations_reader` is what automations read it as; it must exist
-- (`CREATE ROLE automations_reader NOLOGIN`).

CREATE TYPE order_status AS ENUM ('open', 'paid', 'shipped');
CREATE DOMAIN amount AS numeric(12, 2) CHECK (VALUE >= 0);
CREATE DOMAIN price AS amount;

-- Records every change of the tables whose trigger runs it.
CREATE TABLE changes (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    table_name text NOT NULL,
    row_data   jsonb NOT NULL
);
CREATE FUNCTION audit_row() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO changes (table_name, row_data) VALUES (TG_TABLE_NAME, to_jsonb(NEW));
    RETURN NEW;
END;
$$;

CREATE TABLE districts (
    id        bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name      text NOT NULL,
    parent_id bigint REFERENCES districts (id)
);
CREATE INDEX ON districts (parent_id);
COMMENT ON TABLE districts IS 'An area the shop delivers to, within a larger one.';
COMMENT ON COLUMN districts.id IS 'The district.';
COMMENT ON COLUMN districts.name IS 'What the district is called.';
COMMENT ON COLUMN districts.parent_id IS 'The district it lies within, if any.';

CREATE TABLE customers (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    district_id bigint NOT NULL REFERENCES districts (id),
    name        text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    birthday    date,
    tags        text[] NOT NULL DEFAULT '{}',
    notes       text
);
CREATE INDEX ON customers (district_id);
COMMENT ON TABLE customers IS 'Someone who buys.';
COMMENT ON COLUMN customers.id IS 'The customer.';
COMMENT ON COLUMN customers.district_id IS 'Where the customer is delivered to.';
COMMENT ON COLUMN customers.name IS 'The customer''s full name.';
COMMENT ON COLUMN customers.created_at IS 'When the customer signed up.';
COMMENT ON COLUMN customers.birthday IS 'The customer''s birthday, if they told.';
COMMENT ON COLUMN customers.tags IS 'Labels the shop gave the customer.';

CREATE TABLE products (
    id         uuid PRIMARY KEY,
    name       text NOT NULL,
    price      price NOT NULL,
    active     boolean NOT NULL DEFAULT true,
    attributes jsonb NOT NULL DEFAULT '{}'
);
COMMENT ON TABLE products IS 'Something the shop sells.';
COMMENT ON COLUMN products.id IS 'The product.';
COMMENT ON COLUMN products.name IS 'What the product is called.';
COMMENT ON COLUMN products.price IS 'What one unit costs.';
COMMENT ON COLUMN products.active IS 'Whether it is on sale.';
COMMENT ON COLUMN products.attributes IS 'Free-form properties: size, colour.';
CREATE TRIGGER audit AFTER INSERT OR UPDATE ON products FOR EACH ROW EXECUTE FUNCTION audit_row();

CREATE TABLE orders (
    id            uuid PRIMARY KEY,
    customer_id   bigint NOT NULL,
    status        order_status NOT NULL DEFAULT 'open',
    total         amount NOT NULL,
    placed_at     timestamptz NOT NULL DEFAULT now(),
    internal_note text,
    CONSTRAINT orders_customer_id_fkey FOREIGN KEY (customer_id) REFERENCES customers (id)
);
CREATE INDEX ON orders (customer_id, placed_at);
COMMENT ON TABLE orders IS 'A purchase.';
COMMENT ON COLUMN orders.id IS 'The order.';
COMMENT ON COLUMN orders.customer_id IS 'Who placed it.';
COMMENT ON COLUMN orders.status IS 'How far along it is.';
COMMENT ON COLUMN orders.total IS 'What it costs, every line together.';
COMMENT ON COLUMN orders.placed_at IS 'When it was placed.';
COMMENT ON CONSTRAINT orders_customer_id_fkey ON orders IS 'The customer who placed the order.';
CREATE TRIGGER audit AFTER INSERT OR UPDATE ON orders FOR EACH ROW EXECUTE FUNCTION audit_row();

CREATE TABLE order_lines (
    order_id   uuid NOT NULL REFERENCES orders (id),
    product_id uuid NOT NULL REFERENCES products (id),
    quantity   integer NOT NULL,
    PRIMARY KEY (order_id, product_id)
);
COMMENT ON TABLE order_lines IS 'A product in an order.';
COMMENT ON COLUMN order_lines.order_id IS 'The order.';
COMMENT ON COLUMN order_lines.product_id IS 'The product.';
COMMENT ON COLUMN order_lines.quantity IS 'How many units.';

-- Shipped lines, by the day they left, partitioned by year.
CREATE TABLE shipments (
    order_id   uuid NOT NULL,
    product_id uuid NOT NULL,
    shipped_on date NOT NULL,
    CONSTRAINT line FOREIGN KEY (product_id, order_id) REFERENCES order_lines (product_id, order_id)
) PARTITION BY RANGE (shipped_on);
CREATE TABLE shipments_2026 PARTITION OF shipments FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
CREATE INDEX ON shipments (order_id, product_id);
COMMENT ON TABLE shipments IS 'A line of an order on its way.';
COMMENT ON COLUMN shipments.order_id IS 'The order.';
COMMENT ON COLUMN shipments.product_id IS 'The product.';
COMMENT ON COLUMN shipments.shipped_on IS 'The day it left.';

CREATE TABLE transfers (
    id             bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    origin_id      bigint NOT NULL REFERENCES districts (id),
    destination_id bigint NOT NULL REFERENCES districts (id)
);
CREATE INDEX ON transfers (origin_id);
CREATE INDEX ON transfers (destination_id);
COMMENT ON TABLE transfers IS 'Stock moved from one district to another.';
COMMENT ON COLUMN transfers.id IS 'The transfer.';
COMMENT ON COLUMN transfers.origin_id IS 'Where the stock left.';
COMMENT ON COLUMN transfers.destination_id IS 'Where it arrived.';

CREATE TABLE payouts (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    customer_id bigint NOT NULL REFERENCES customers (id),
    amount      amount NOT NULL
);
COMMENT ON TABLE payouts IS 'Money paid back to a customer.';

CREATE SCHEMA ledger;
CREATE TABLE ledger.entries (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    customer_id bigint NOT NULL REFERENCES customers (id),
    amount      amount NOT NULL
);
CREATE INDEX ON ledger.entries (customer_id);
COMMENT ON COLUMN ledger.entries.id IS 'The entry.';
COMMENT ON COLUMN ledger.entries.customer_id IS 'Whose account it is in.';
COMMENT ON COLUMN ledger.entries.amount IS 'How much.';

-- What automations read: every table but the audit log and the payouts, and
-- of the orders every column but the internal note. The ledger's table is
-- granted, its schema is not.
GRANT SELECT ON districts, customers, products, order_lines, shipments, transfers TO automations_reader;
GRANT SELECT (id, customer_id, status, total, placed_at) ON orders TO automations_reader;
GRANT SELECT ON ledger.entries TO automations_reader;
