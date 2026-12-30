from odoo import api, fields, models


class LibraryLoan(models.Model):
    _name = 'library.loan'
    _description = "Loan"
    _inherit = ['mail.thread', 'portal.mixin']
    _order = 'date_due desc, id desc'

    book_id = fields.Many2one('library.book', required=True, index=True, ondelete='restrict')
    company_id = fields.Many2one(related='book_id.company_id', store=True, index=True)
    borrower_id = fields.Many2one('res.partner', required=True, index=True)
    date_due = fields.Date(required=True)
    date_returned = fields.Date()
    days = fields.Integer(default=14)
    fee = fields.Float()
    note = fields.Text()
    state = fields.Selection(
        [('open', "Open"), ('returned', "Returned"), ('late', "Late")],
        default='open', required=True, index=True,
    )

    def action_return(self):
        self.write({'state': 'returned', 'date_returned': fields.Date.context_today(self)})

    def _close(self):
        """Return the loans and tell the borrowers."""
        today = fields.Date.context_today(self)
        for loan in self:
            if loan.state == 'returned':
                return True
            loan.write({'state': 'returned', 'date_returned': today})
            loan.message_post(
                body=self.env._("Thank you for returning %s.", loan.book_id.name),
                partner_ids=loan.borrower_id.ids,
            )
        return True
