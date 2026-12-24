-- Every sign-in deletes expired ceremonies.
CREATE INDEX ceremonies_expires ON ceremonies (expires_at);
