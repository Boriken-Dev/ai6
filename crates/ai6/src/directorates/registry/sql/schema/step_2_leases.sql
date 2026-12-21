INSERT INTO ai6_leases (name, holder, expires, term)
SELECT 'headquarters', station, expires, term FROM ai6_headquarters WHERE true
ON CONFLICT (name) DO NOTHING;
DROP TABLE IF EXISTS ai6_headquarters;
