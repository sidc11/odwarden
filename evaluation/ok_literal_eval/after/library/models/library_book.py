import ast

from odoo import api, fields, models


class LibraryBook(models.Model):
    _name = 'library.book'
    _description = "Book"
    _inherit = ['mail.thread']
    _order = 'name, id'

    name = fields.Char(required=True, index='trigram')
    isbn = fields.Char("ISBN", index=True)
    author_id = fields.Many2one('res.partner', index=True)
    company_id = fields.Many2one('res.company', required=True, default=lambda self: self.env.company)
    pages = fields.Integer()
    dimensions = fields.Char(help="Width and height in centimetres, for example (12, 19)")
    price = fields.Float()
    state = fields.Selection(
        [('draft', "Draft"), ('available', "Available"), ('lost', "Lost")],
        default='draft', required=True, tracking=True,
    )
    loan_ids = fields.One2many('library.loan', 'book_id')

    def action_make_available(self):
        self.state = 'available'

    def _get_dimensions(self):
        """Return the width and height, or None when they are not known."""
        self.ensure_one()
        try:
            value = ast.literal_eval(self.dimensions or '')
        except (ValueError, SyntaxError, TypeError, MemoryError, RecursionError):
            return None
        is_pair = isinstance(value, tuple) and len(value) == 2
        return value if is_pair and all(isinstance(size, (int, float)) for size in value) else None
