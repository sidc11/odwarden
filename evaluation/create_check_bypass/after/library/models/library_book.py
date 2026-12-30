from odoo import api, fields, models
from odoo.exceptions import AccessError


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
    price = fields.Float()
    state = fields.Selection(
        [('draft', "Draft"), ('available', "Available"), ('lost', "Lost")],
        default='draft', required=True, tracking=True,
    )
    loan_ids = fields.One2many('library.loan', 'book_id')

    def action_make_available(self):
        self.state = 'available'

    @api.model_create_multi
    def create(self, vals_list):
        if not self.env.user.has_group('library.group_library_manager'):
            if any('price' in vals for vals in vals_list):
                raise AccessError(self.env._("Only managers can set the price of a book."))
        return super().create(vals_list)

    def write(self, vals):
        if 'price' in vals and not self.env.user.has_group('library.group_library_manager'):
            raise AccessError(self.env._("Only managers can set the price of a book."))
        return super().write(vals)
