"""Creates, looks into or drops one temporary database of `odwarden try`."""
import json
import re
import sys

try:
    import psycopg2
except ImportError:
    sys.exit("no psycopg2")

job = json.load(sys.stdin)
name = job["name"]
if not re.fullmatch(r"odwarden_test_[0-9a-f]{16}", name):
    sys.exit("this is not a temporary database")


def connect(database):
    connection = psycopg2.connect(dbname=database, connect_timeout=10, **job["connection"])
    connection.autocommit = True
    return connection.cursor()


try:
    if job["action"] == "create":
        connect(job["system"]).execute(
            f"CREATE DATABASE \"{name}\" ENCODING 'unicode' LC_COLLATE 'C' TEMPLATE template0"
        )
        print("created")
        try:
            connect(name).execute("CREATE EXTENSION IF NOT EXISTS pg_trgm")
        except psycopg2.Error:
            pass  # Odoo also works without it.
    elif job["action"] == "state":
        cursor = connect(name)
        cursor.execute("SELECT state FROM ir_module_module WHERE name = %s", (job["module"],))
        row = cursor.fetchone()
        print(row[0] if row else "unknown")
    elif job["action"] == "drop":
        connect(job["system"]).execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
        print("dropped")
except psycopg2.errors.DuplicateDatabase:
    sys.exit("exists")
except psycopg2.Error as error:
    sys.exit(str(error).strip() or type(error).__name__)
