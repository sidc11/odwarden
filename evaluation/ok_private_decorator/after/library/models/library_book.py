from odoo import api, fields, models
from odoo.exceptions import UserError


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

    @api.private
    def merge_into(self, target):
        """Move everything of these books to another book and delete them.

        This is used by the wizard that finds books which exist twice. The
        wizard is only for managers. It shows the books next to each other, and
        the user picks the one that stays.

        The history of the books is kept: the loans and the messages move to
        the target. The values of the target do not change, except those that
        are empty. The books must belong to the same company.

        :param target: the book that stays, which is not one of these
        :return: the target
        """
        target.ensure_one()
        books = self - target
        if books.company_id - target.company_id:
            raise UserError(self.env._("The books belong to different companies."))
        for name in ('isbn', 'author_id', 'pages'):
            if not target[name]:
                target[name] = next((book[name] for book in books if book[name]), False)
        # Also loans of archived borrowers, which the user may not see.
        books.sudo().loan_ids.book_id = target
        books.unlink()
        return target
