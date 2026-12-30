from odoo import fields, models


class LibraryShelf(models.Model):
    _name = 'library.shelf'
    _description = "Shelf"
    _order = 'code'
    _rec_name = 'code'

    code = fields.Char(required=True)
    room = fields.Char()

    _code_unique = models.Constraint('UNIQUE(code)', "Another shelf already has this code.")
